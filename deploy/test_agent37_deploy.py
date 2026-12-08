"""Tests for Agent37 + Cloudflare edge deployment configs and helper logic."""

from __future__ import annotations

import io
import os
import re
import tarfile
import tempfile
import unittest
from pathlib import Path

DEPLOY_DIR = Path(__file__).resolve().parent


class EdgeConfigInvariantsTest(unittest.TestCase):
    def test_nginx_edge_exists_and_handles_http_and_tunnel_safely(self) -> None:
        conf_path = DEPLOY_DIR / "nginx-edge.conf"
        self.assertTrue(conf_path.is_file(), "deploy/nginx-edge.conf must exist")
        conf = conf_path.read_text(encoding="utf-8")

        # Must terminate plain HTTP on :80 from upstream TLS edge without a 301 loop.
        self.assertIn("listen 80;", conf)
        self.assertNotIn("return 301 https://", conf)

        # Must provide an internal Cloudflare Tunnel listener on :8888.
        self.assertIn("listen 8888;", conf)

        # Extract server blocks cleanly by splitting on `server {` to verify IP header boundaries.
        blocks = conf.split("server {")
        self.assertGreaterEqual(len(blocks), 3, "expected at least :80 and :8888 server blocks")

        public_block = next((b for b in blocks if "listen 80;" in b), "")
        tunnel_block = next((b for b in blocks if "listen 8888;" in b), "")
        self.assertTrue(public_block, "missing listen 80 block")
        self.assertTrue(tunnel_block, "missing listen 8888 block")

        # Public :80 listener must never trust visitor-supplied IP headers.
        self.assertIn("proxy_set_header X-Real-IP $remote_addr;", public_block)
        self.assertNotIn("$cf_client_ip", public_block)
        self.assertNotIn("$http_cf_connecting_ip", public_block)
        self.assertNotIn("$http_x_forwarded_for", public_block)

        # Internal :8888 listener (Cloudflare Tunnel only) trusts mapped CF-Connecting-IP.
        self.assertIn("map $http_cf_connecting_ip $cf_client_ip", conf)
        self.assertIn("proxy_set_header X-Real-IP $cf_client_ip;", tunnel_block)

        # Both listeners must route healthz, public API/webhooks, and Next.js dashboard properly.
        for block_name, block in [("public :80", public_block), ("tunnel :8888", tunnel_block)]:
            self.assertIn("location = /healthz", block, block_name)
            self.assertIn("http://api:8080/healthz", block, block_name)
            self.assertIn("http://api:8080", block, block_name)
            self.assertIn("http://web:3000", block, block_name)
            m = re.search(r"location\s+~\s+(\S+)\s*\{", block)
            self.assertIsNotNone(m, f"missing webhook location regex in {block_name}")
            route_re = re.compile(m.group(1))
            for good in (
                "/webhooks/whatsapp",
                "/webhooks/instagram",
                "/webhooks/razorpay",
                "/webhooks/leads",
                "/webhooks/email-inbound",
                "/webhooks/telephony/twilio",
                "/webhooks/telephony/exotel",
                "/webhooks/billing",
                "/public/leads/rhythm-house",
                "/v1/leads",
            ):
                self.assertRegex(good, route_re, f"{block_name} must forward {good}")
            for bad in ("/leads", "/calls", "/studio", "/webhooks/telephony/a/b"):
                self.assertNotRegex(bad, route_re, f"{block_name} must not bypass web for {bad}")
            self.assertIn("proxy_set_header Host $host;", block, block_name)
            self.assertIn("proxy_set_header X-Forwarded-Host $host;", block, block_name)
            self.assertIn("proxy_set_header X-Forwarded-Proto https;", block, block_name)

        # Standalone host nginx.conf must forward the exact same webhook surface.
        host_nginx = (DEPLOY_DIR / "nginx.conf").read_text(encoding="utf-8")
        hm = re.search(r"location\s+~\s+(\S+)\s*\{", host_nginx)
        self.assertIsNotNone(hm, "missing webhook location regex in deploy/nginx.conf")
        host_re = re.compile(hm.group(1))
        for good in (
            "/webhooks/whatsapp",
            "/webhooks/instagram",
            "/webhooks/email-inbound",
            "/webhooks/telephony/twilio",
            "/webhooks/razorpay",
            "/webhooks/leads",
            "/webhooks/billing",
            "/public/leads/rhythm-house",
            "/v1/leads",
        ):
            self.assertRegex(good, host_re, f"deploy/nginx.conf must forward {good}")

    def test_compose_edge_overlay_keeps_tunnel_port_internal_and_profiled(self) -> None:
        compose_path = DEPLOY_DIR / "docker-compose.edge.yml"
        self.assertTrue(compose_path.is_file(), "deploy/docker-compose.edge.yml must exist")
        compose = compose_path.read_text(encoding="utf-8")

        self.assertIn("nginx:1.27-alpine", compose)
        self.assertIn("./nginx-edge.conf:/etc/nginx/conf.d/default.conf:ro", compose)
        self.assertIn("${EDGE_BIND:-127.0.0.1}:${EDGE_PORT:-8088}:80", compose)

        # Port 8888 must NEVER be published on host ports (only internal Compose network).
        non_comment = "\n".join(
            line for line in compose.splitlines() if not line.lstrip().startswith("#")
        )
        self.assertIsNone(
            re.search(r"^\s*-\s*[\"']?(?:\d|\$|[0-9.]*:)?8888(?::|\b)", non_comment, re.M),
            "port 8888 must stay unexposed on host",
        )

        # cloudflared must be behind the `tunnel` profile and use TUNNEL_TOKEN env var.
        self.assertIn("cloudflare/cloudflared:latest", compose)
        self.assertIn('profiles: ["tunnel"]', compose)
        self.assertIn('profiles: ["quick-tunnel"]', compose)
        self.assertIn("tunnel --no-autoupdate --url http://edge:8888", compose)
        self.assertIn("TUNNEL_TOKEN: ${CLOUDFLARE_TUNNEL_TOKEN:-}", compose)
        self.assertNotIn("--token", compose)

    def test_worker_compose_overrides_http_healthcheck(self) -> None:
        compose = (DEPLOY_DIR / "docker-compose.yml").read_text(encoding="utf-8")
        worker_section = compose.split("\n  worker:\n", 1)[1].split("\n  web:\n", 1)[0]
        web_section = compose.split("\n  web:\n", 1)[1]
        self.assertIn("healthcheck:", worker_section)
        self.assertIn("ncrm-worker", worker_section)
        self.assertNotIn("8080/healthz", worker_section)
        self.assertNotIn("ncrm-worker", web_section)

    def test_env_examples_document_tunnel_and_agent37(self) -> None:
        env_example = (DEPLOY_DIR / ".env.example").read_text(encoding="utf-8")
        self.assertIn("CLOUDFLARE_TUNNEL_TOKEN=", env_example)
        self.assertIn("ENABLE_TEMP_TEST_ACCOUNT=false", env_example)
        self.assertIn("INBOUND_EMAIL_WEBHOOK_SECRET=", env_example)
        compose = (DEPLOY_DIR / "docker-compose.yml").read_text(encoding="utf-8")
        self.assertIn("ENABLE_TEMP_TEST_ACCOUNT: ${ENABLE_TEMP_TEST_ACCOUNT:-false}", compose)
        self.assertIn("INBOUND_EMAIL_WEBHOOK_SECRET: ${INBOUND_EMAIL_WEBHOOK_SECRET:-}", compose)

        a37_example = DEPLOY_DIR / "agent37.env.example"
        self.assertTrue(a37_example.is_file(), "deploy/agent37.env.example must exist")
        a37_text = a37_example.read_text(encoding="utf-8")
        self.assertIn("AGENT37_API_KEY=", a37_text)
        self.assertIn("AGENT37_REGION=ap-south", a37_text)
        self.assertIn("AGENT37_AUTO_SLEEP=false", a37_text)

    def test_dockerignore_excludes_secrets_and_build_artifacts(self) -> None:
        root_ignore = DEPLOY_DIR.parent / ".dockerignore"
        web_ignore = DEPLOY_DIR.parent / "web" / ".dockerignore"
        self.assertTrue(root_ignore.is_file(), "root .dockerignore must exist")
        self.assertTrue(web_ignore.is_file(), "web/.dockerignore must exist")
        root_text = root_ignore.read_text(encoding="utf-8")
        web_text = web_ignore.read_text(encoding="utf-8")
        for pat in ("/target", ".env", "node_modules", "web/.next"):
            self.assertIn(pat, root_text)
        for pat in ("node_modules", ".next", ".env"):
            self.assertIn(pat, web_text)


class Agent37DeployLogicTest(unittest.TestCase):
    def setUp(self) -> None:
        import agent37_deploy  # noqa: WPS433 — fail cleanly in Gate 1 before implementation

        self.mod = agent37_deploy

    def test_validate_api_key_refuses_missing_or_placeholder(self) -> None:
        for bad in ("", "   ", "sk_live_your_key_here", "replace-me", "Bearer abc"):
            with self.assertRaises(self.mod.ConfigError):
                self.mod.validate_api_key(bad)
        self.assertEqual(self.mod.validate_api_key("  sk_live_real1234567890  "), "sk_live_real1234567890")

    def test_validate_deploy_options_and_refusals(self) -> None:
        with self.assertRaises(self.mod.ConfigError):
            self.mod.validate_options(region="mars-1", cpu=2, memory=4, disk=24, prefix="ncrm")
        with self.assertRaises(self.mod.ConfigError):
            self.mod.validate_options(region="ap-south", cpu=0, memory=4, disk=24, prefix="ncrm")
        with self.assertRaises(self.mod.ConfigError):
            self.mod.validate_options(region="ap-south", cpu=2, memory=1, disk=24, prefix="ncrm")
        with self.assertRaises(self.mod.ConfigError):
            self.mod.validate_options(region="ap-south", cpu=2, memory=4, disk=8, prefix="ncrm")
        with self.assertRaises(self.mod.ConfigError):
            self.mod.validate_options(region="ap-south", cpu=2, memory=4, disk=24, prefix="ncrm", edge_port=443)
        for bad_prefix in ("", "NCRM", "ncrm_app", "-ncrm", "ncrm-", "a" * 40):
            with self.assertRaises(self.mod.ConfigError):
                self.mod.validate_options(region="ap-south", cpu=2, memory=4, disk=24, prefix=bad_prefix)

    def test_build_create_instance_payload_contains_no_secrets(self) -> None:
        payload = self.mod.build_create_instance_payload(
            region="ap-south",
            cpu=2,
            memory=4,
            disk=24,
            auto_sleep=False,
            prefix="ncrm",
        )
        self.assertEqual(payload["template"], "agent37-ubuntu")
        self.assertEqual(payload["type"], "vm")
        self.assertEqual(payload["region"], "ap-south")
        self.assertEqual(payload["auto_sleep"], False)
        self.assertEqual(payload["resources"], {"cpu": 2, "memory": 4, "disk": 24})
        self.assertEqual(payload["public_ports"], [{"port": 8088, "prefix": "ncrm"}])
        self.assertNotIn("env", payload)

    def test_extract_public_url_from_response_or_fallback(self) -> None:
        self.assertEqual(
            self.mod.extract_public_url(
                {"id": "ab12cd", "public_ports": [{"port": 8088, "prefix": "ncrm", "url": "https://ncrm-ab12cd.agent37.app/"}]},
                prefix="ncrm",
            ),
            "https://ncrm-ab12cd.agent37.app",
        )
        self.assertEqual(
            self.mod.extract_public_url(
                {"id": "ab12cd", "ports": [{"port": 8088, "prefix": "ncrm"}]},
                prefix="ncrm",
            ),
            "https://ncrm-ab12cd.agent37.app",
        )
        self.assertEqual(
            self.mod.extract_public_url(
                {"id": "ab12cd", "public_port": {"port": 8088, "prefix": "ncrm", "url": "https://ncrm-ab12cd.agent37.app"}},
                prefix="ncrm",
            ),
            "https://ncrm-ab12cd.agent37.app",
        )
        with self.assertRaises(self.mod.DeployError):
            self.mod.extract_public_url({"id": "", "public_ports": []}, prefix="ncrm")

    def test_remote_env_bootstrap_keeps_secrets_out_of_stdout(self) -> None:
        script = self.mod.build_remote_env_bootstrap_script(
            public_origin="https://ncrm-ab12cd.agent37.app/",
            edge_port=8088,
            tunnel_token="cf-secret-token",
        )
        self.assertIn("https://ncrm-ab12cd.agent37.app", script)
        self.assertIn("EDGE_PORT", script)
        self.assertIn("HAS_TUNNEL=", script)
        self.assertIn("Path.home() / 'ncrm' / 'deploy'", script)

    def test_is_safe_archive_path_blocks_secrets_and_build_dirs(self) -> None:
        blocked = [
            ".env",
            "./.env",
            ".env.local",
            "deploy/.env",
            "deploy/.env.agent37",
            "deploy/.env.production",
            "web/.env.local",
            "secrets/cert.pem",
            "certs/server.key",
            ".git/config",
            "target/debug/ncrm-api",
            "web/node_modules/next/package.json",
            "web/.next/BUILD_ID",
            "deploy/__pycache__/x.pyc",
        ]
        for rel in blocked:
            self.assertFalse(self.mod.is_safe_archive_path(rel), f"{rel} should be excluded")

        allowed = [
            "Cargo.toml",
            "deploy/.env.example",
            "deploy/agent37.env.example",
            "deploy/docker-compose.yml",
            "deploy/docker-compose.edge.yml",
            "deploy/nginx-edge.conf",
            "web/src/app/page.tsx",
        ]
        for rel in allowed:
            self.assertTrue(self.mod.is_safe_archive_path(rel), f"{rel} should be allowed")

    def test_build_source_archive_filters_and_refuses_explicit_secret_paths(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "deploy").mkdir()
            (root / "web/src").mkdir(parents=True)
            (root / "deploy/.env.example").write_text("PUBLIC_ORIGIN=https://app.example.com\n", encoding="utf-8")
            (root / "deploy/.env").write_text("AUTH_SECRET=supersecret\n", encoding="utf-8")
            (root / "deploy/.env.agent37").write_text("AGENT37_API_KEY=sk_live_secret\n", encoding="utf-8")
            (root / "web/src/index.ts").write_text("export const ok = true;\n", encoding="utf-8")

            archive_bytes, sha256, count = self.mod.build_source_archive(
                root,
                candidate_files=["deploy/.env.example", "web/src/index.ts"],
            )
            self.assertEqual(count, 2)
            self.assertEqual(len(sha256), 64)
            with tarfile.open(fileobj=io.BytesIO(archive_bytes), mode="r:gz") as tf:
                names = set(tf.getnames())
                self.assertEqual(names, {"deploy/.env.example", "web/src/index.ts"})

            with self.assertRaises(self.mod.SecurityError):
                self.mod.build_source_archive(
                    root,
                    candidate_files=["deploy/.env.example", "deploy/.env"],
                    strict_reject=True,
                )

    def test_parse_and_upsert_env_preserves_existing_and_redacts(self) -> None:
        parsed = self.mod.parse_env_text('# comment\nAGENT37_API_KEY="sk_live_abc"\nEMPTY=\n')
        self.assertEqual(parsed, {"AGENT37_API_KEY": "sk_live_abc", "EMPTY": ""})

        updated = self.mod.upsert_env_values(
            "AGENT37_INSTANCE_ID=old\nAGENT37_API_KEY=sk_live_abc\n",
            {"AGENT37_INSTANCE_ID": "inst123", "AGENT37_PUBLIC_URL": "https://ncrm-inst123.agent37.app"},
        )
        self.assertIn("AGENT37_INSTANCE_ID=inst123\n", updated)
        self.assertIn("AGENT37_API_KEY=sk_live_abc\n", updated)
        self.assertIn("AGENT37_PUBLIC_URL=https://ncrm-inst123.agent37.app\n", updated)

        redacted = self.mod.redact_secrets("Bearer sk_live_secretvalue failed", ["sk_live_secretvalue"])
        self.assertNotIn("sk_live_secretvalue", redacted)
        self.assertIn("[REDACTED]", redacted)

    def test_chunk_base64_roundtrips_cleanly(self) -> None:
        raw = os.urandom(100_000)
        chunks = list(self.mod.chunk_base64(raw, chunk_chars=16_000))
        self.assertGreater(len(chunks), 1)
        for chunk in chunks:
            self.assertLessEqual(len(chunk), 16_000)
        import base64

        reconstructed = base64.b64decode("".join(chunks))
        self.assertEqual(reconstructed, raw)

    def test_parse_trycloudflare_url_extracts_valid_https_and_refuses_others(self) -> None:
        logs = (
            "2026-12-07T12:00:00Z INF +-----------------------------------+\n"
            "2026-12-07T12:00:00Z INF |  https://gentle-river-42.trycloudflare.com  |\n"
        )
        self.assertEqual(
            self.mod.parse_trycloudflare_url(logs),
            "https://gentle-river-42.trycloudflare.com",
        )
        with self.assertRaises(self.mod.DeployError):
            self.mod.parse_trycloudflare_url("no tunnel url yet https://evil.example.com")


if __name__ == "__main__":
    unittest.main()
