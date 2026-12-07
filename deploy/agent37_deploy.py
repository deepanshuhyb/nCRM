#!/usr/bin/env python3
"""Deploy ncrm onto an Agent37 Ubuntu VM with Docker Compose + edge nginx + optional Cloudflare Tunnel."""

from __future__ import annotations

import argparse
import base64
import hashlib
import io
import json
import os
import re
import shlex
import subprocess
import sys
import tarfile
import time
import urllib.error
import urllib.request
from pathlib import Path, PurePosixPath
from typing import Any, Iterable

API_BASE_URL = "https://api.agent37.com/v1"
SANDBOX_BASE_URL = "https://sandbox.agent37.app/v1"
ALLOWED_REGIONS = ("ap-south", "us", "eu")
PREFIX_RE = re.compile(r"^[a-z0-9](?:[a-z0-9-]{0,30}[a-z0-9])?$")
PLACEHOLDER_KEY_TOKENS = ("your_key", "replace", "example", "changeme", "<", ">")
ALLOWED_ENV_EXAMPLES = {".env.example", "agent37.env.example"}
BLOCKED_DIR_PARTS = {".git", "target", "node_modules", ".next", "__pycache__"}
BLOCKED_SUFFIXES = (".pem", ".key", ".p12", ".pfx", ".pyc")


class ConfigError(ValueError):
    """Raised when deployment configuration or CLI options are invalid."""


class SecurityError(RuntimeError):
    """Raised when an unsafe file or secret exposure is detected."""


class DeployError(RuntimeError):
    """Raised when an Agent37 API or remote VM deployment step fails."""


class _NoRedirectHandler(urllib.request.HTTPRedirectHandler):
    """Disable HTTP redirects so auth headers cannot be forwarded off-origin."""

    def redirect_request(self, req: Any, fp: Any, code: int, msg: str, headers: Any, newurl: str) -> None:
        return None


_OPENER = urllib.request.build_opener(_NoRedirectHandler())


def redact_secrets(text: str, secrets_to_mask: Iterable[str]) -> str:
    """Replace any non-empty secret strings in logs or error text."""
    out = text
    for secret in secrets_to_mask:
        if secret and len(secret) >= 6:
            out = out.replace(secret, "[REDACTED]")
    return out


def validate_api_key(raw_key: str) -> str:
    """Validate that an Agent37 API key is non-empty and not an obvious placeholder."""
    key = raw_key.strip()
    if not key:
        raise ConfigError("AGENT37_API_KEY is missing. Set it in deploy/.env.agent37 or your environment.")
    lower = key.lower()
    if any(token in lower for token in PLACEHOLDER_KEY_TOKENS) or " " in key:
        raise ConfigError("AGENT37_API_KEY looks like a placeholder or contains spaces.")
    return key


def validate_options(*, region: str, cpu: int, memory: int, disk: int, prefix: str, edge_port: int = 8088) -> None:
    """Validate VM sizing, region, edge port, and public-port prefix options."""
    if region not in ALLOWED_REGIONS:
        raise ConfigError(f"Unsupported region {region!r}; choose one of {', '.join(ALLOWED_REGIONS)}.")
    if cpu < 1 or cpu > 32:
        raise ConfigError(f"Invalid CPU count {cpu}; must be between 1 and 32.")
    if memory < 2 or memory > 128:
        raise ConfigError(f"Invalid memory size {memory} GB; minimum 2 GB is required.")
    if disk < 16 or disk > 500:
        raise ConfigError(f"Invalid disk size {disk} GB; at least 16 GB is needed for Docker + Rust builds.")
    if edge_port != 80 and not (1024 <= edge_port <= 65535):
        raise ConfigError(f"Invalid edge port {edge_port}; use 80 or an unprivileged port (1024-65535).")
    if not PREFIX_RE.match(prefix):
        raise ConfigError(
            "Invalid public port prefix; use 1-32 lowercase letters, digits, or hyphens starting/ending cleanly."
        )


def parse_env_text(text: str) -> dict[str, str]:
    """Parse simple KEY=VALUE dotenv files without executing shell code."""
    values: dict[str, str] = {}
    for line in text.splitlines():
        stripped = line.strip()
        if not stripped or stripped.startswith("#") or "=" not in stripped:
            continue
        key, raw_val = stripped.split("=", 1)
        key = key.strip()
        if not key:
            continue
        val = raw_val.strip()
        if len(val) >= 2 and val[0] == val[-1] and val[0] in ("'", '"'):
            val = val[1:-1]
        values[key] = val
    return values


def upsert_env_values(text: str, updates: dict[str, str]) -> str:
    """Update or append keys in dotenv text while keeping existing comments and order."""
    lines = text.splitlines()
    seen: set[str] = set()
    out: list[str] = []
    for line in lines:
        stripped = line.strip()
        if stripped and not stripped.startswith("#") and "=" in stripped:
            key = stripped.split("=", 1)[0].strip()
            if key in updates:
                out.append(f"{key}={updates[key]}")
                seen.add(key)
                continue
        out.append(line)
    for key, val in updates.items():
        if key not in seen:
            out.append(f"{key}={val}")
    return "\n".join(out).rstrip("\n") + "\n"


def is_safe_archive_path(rel_path: str) -> bool:
    """Return True only for repository files safe to ship to the remote VM."""
    raw = rel_path.strip()
    if not raw or raw.startswith("/"):
        return False
    posix = PurePosixPath(raw)
    if posix.is_absolute() or ".." in posix.parts:
        return False
    parts = [p for p in posix.parts if p not in ("", ".")]
    if not parts:
        return False
    if any(part in BLOCKED_DIR_PARTS for part in parts):
        return False
    name = parts[-1]
    if name == ".env" or name.startswith(".env."):
        return name in ALLOWED_ENV_EXAMPLES
    if posix.as_posix().lower().endswith(BLOCKED_SUFFIXES):
        return False
    return True


def list_repo_files(repo_root: Path) -> list[str]:
    """Collect tracked and untracked-but-unignored files via git ls-files."""
    proc = subprocess.run(
        ["git", "-C", str(repo_root), "ls-files", "--cached", "--others", "--exclude-standard"],
        check=True,
        capture_output=True,
        text=True,
    )
    files: list[str] = []
    for line in proc.stdout.splitlines():
        rel = line.strip()
        if rel and (repo_root / rel).is_file():
            files.append(rel)
    return sorted(set(files))


def build_source_archive(
    repo_root: Path,
    *,
    candidate_files: Iterable[str] | None = None,
    strict_reject: bool = False,
) -> tuple[bytes, str, int]:
    """Package filtered source files into a deterministic-header gzip tarball."""
    candidates = list(candidate_files) if candidate_files is not None else list_repo_files(repo_root)
    buf = io.BytesIO()
    count = 0
    with tarfile.open(fileobj=buf, mode="w:gz") as tf:
        for rel in sorted(set(candidates)):
            if not is_safe_archive_path(rel):
                if strict_reject:
                    raise SecurityError(f"Refusing to pack blocked path {rel!r} into deploy archive.")
                continue
            full = (repo_root / rel).resolve()
            if not str(full).startswith(str(repo_root.resolve()) + os.sep) or not full.is_file():
                continue
            info = tf.gettarinfo(str(full), arcname=Path(rel).as_posix())
            if info.issym() or info.islnk():
                if strict_reject:
                    raise SecurityError(f"Refusing symlink {rel!r} in deploy archive.")
                continue
            info.uid = 0
            info.gid = 0
            info.uname = "root"
            info.gname = "root"
            with full.open("rb") as fh:
                tf.addfile(info, fh)
            count += 1
    data = buf.getvalue()
    sha256 = hashlib.sha256(data).hexdigest()
    return data, sha256, count


def chunk_base64(raw: bytes, *, chunk_chars: int = 48_000) -> Iterable[str]:
    """Encode bytes to base64 and yield fixed-size ASCII chunks."""
    if chunk_chars < 4 or chunk_chars % 4 != 0:
        raise ConfigError("chunk_chars must be a positive multiple of 4.")
    encoded = base64.b64encode(raw).decode("ascii")
    for idx in range(0, len(encoded), chunk_chars):
        yield encoded[idx : idx + chunk_chars]


def build_create_instance_payload(
    *,
    region: str,
    cpu: int,
    memory: int,
    disk: int,
    auto_sleep: bool,
    prefix: str,
    edge_port: int = 8088,
) -> dict[str, Any]:
    """Build the Agent37 VM creation payload with zero secret env vars."""
    validate_options(region=region, cpu=cpu, memory=memory, disk=disk, prefix=prefix, edge_port=edge_port)
    return {
        "template": "agent37-ubuntu",
        "type": "vm",
        "region": region,
        "resources": {"cpu": cpu, "memory": memory, "disk": disk},
        "auto_sleep": auto_sleep,
        "public_ports": [{"port": edge_port, "prefix": prefix}],
    }


def extract_public_url(instance_or_ports: dict[str, Any], *, prefix: str, target_port: int = 8088) -> str:
    """Extract or derive the HTTPS public-port URL for an Agent37 instance."""
    ports = None
    for key in ("public_ports", "ports", "data", "items"):
        candidate = instance_or_ports.get(key)
        if isinstance(candidate, list):
            ports = candidate
            break
    if ports is None and isinstance(instance_or_ports.get("public_port"), dict):
        ports = [instance_or_ports["public_port"]]

    if isinstance(ports, list):
        for entry in ports:
            if not isinstance(entry, dict):
                continue
            url = entry.get("url")
            if isinstance(url, str) and url.strip().startswith("https://"):
                if entry.get("port") in (None, target_port) or entry.get("prefix") == prefix:
                    return url.strip().rstrip("/")
        for entry in ports:
            if not isinstance(entry, dict):
                continue
            if entry.get("port") == target_port:
                inst_id = str(instance_or_ports.get("id") or "").strip()
                entry_prefix = str(entry.get("prefix") or prefix).strip()
                if inst_id and entry_prefix:
                    return f"https://{entry_prefix}-{inst_id}.agent37.app"

    direct_url = instance_or_ports.get("url")
    if isinstance(direct_url, str) and direct_url.strip().startswith("https://"):
        return direct_url.strip().rstrip("/")

    inst_id = str(instance_or_ports.get("id") or "").strip()
    if inst_id and ports:
        return f"https://{prefix}-{inst_id}.agent37.app"
    raise DeployError(f"Could not determine an HTTPS public URL for port {target_port} from Agent37 response.")


TRYCLOUDFLARE_RE = re.compile(r"https://[a-z0-9-]+\.trycloudflare\.com\b")


def parse_trycloudflare_url(log_text: str) -> str:
    """Extract a `https://*.trycloudflare.com` quick-tunnel URL from cloudflared logs."""
    matches = TRYCLOUDFLARE_RE.findall(log_text)
    if not matches:
        raise DeployError("Could not find a https://*.trycloudflare.com URL in cloudflared logs.")
    return matches[-1]


def build_remote_env_bootstrap_script(
    *,
    public_origin: str,
    edge_port: int = 8088,
    edge_bind: str = "0.0.0.0",
    tunnel_token: str = "",
) -> str:
    """Return a remote Python snippet that creates/updates ~/ncrm/deploy/.env cleanly without printing secrets."""
    origin_lit = json.dumps(public_origin.rstrip("/"))
    tunnel_lit = json.dumps(tunnel_token.strip())
    edge_port_lit = json.dumps(str(edge_port))
    edge_bind_lit = json.dumps(edge_bind.strip())
    return f"""python3 - <<'PY'
import pathlib, secrets

deploy_dir = pathlib.Path.home() / 'ncrm' / 'deploy'
env_path = deploy_dir / '.env'
example_path = deploy_dir / '.env.example'
raw = env_path.read_text(encoding='utf-8') if env_path.exists() else example_path.read_text(encoding='utf-8')

vals = {{}}
lines = raw.splitlines()
for line in lines:
    s = line.strip()
    if not s or s.startswith('#') or '=' not in s:
        continue
    k, v = s.split('=', 1)
    vals[k.strip()] = v.strip()

updates = {{'PUBLIC_ORIGIN': {origin_lit}, 'EDGE_PORT': {edge_port_lit}, 'EDGE_BIND': {edge_bind_lit}}}
if not vals.get('POSTGRES_PASSWORD'):
    updates['POSTGRES_PASSWORD'] = secrets.token_hex(24)
if not vals.get('AUTH_SECRET'):
    updates['AUTH_SECRET'] = secrets.token_urlsafe(48)
tunnel_override = {tunnel_lit}
if tunnel_override:
    updates['CLOUDFLARE_TUNNEL_TOKEN'] = tunnel_override

seen = set()
out = []
for line in lines:
    s = line.strip()
    if s and not s.startswith('#') and '=' in s:
        k = s.split('=', 1)[0].strip()
        if k in updates:
            out.append(f'{{k}}={{updates[k]}}')
            seen.add(k)
            continue
    out.append(line)
for k, v in updates.items():
    if k not in seen:
        out.append(f'{{k}}={{v}}')

env_path.write_text('\\n'.join(out).rstrip('\\n') + '\\n', encoding='utf-8')
env_path.chmod(0o600)
has_tunnel = bool(updates.get('CLOUDFLARE_TUNNEL_TOKEN') or vals.get('CLOUDFLARE_TUNNEL_TOKEN'))
print(f'PUBLIC_ORIGIN={{updates["PUBLIC_ORIGIN"]}} HAS_TUNNEL={{int(has_tunnel)}}')
PY"""


class Agent37Client:
    """Minimal Agent37 HTTP client using stdlib urllib with secret redaction."""

    def __init__(self, api_key: str, *, extra_secrets: Iterable[str] = ()) -> None:
        self.api_key = validate_api_key(api_key)
        self.secrets = [self.api_key, *[s for s in extra_secrets if s]]

    def _request(
        self,
        method: str,
        url: str,
        *,
        body: dict[str, Any] | None = None,
        use_sandbox_header: bool = False,
        timeout: int = 120,
    ) -> Any:
        headers = {"Accept": "application/json"}
        if use_sandbox_header:
            headers["X-Agent37-Key"] = self.api_key
        else:
            headers["Authorization"] = f"Bearer {self.api_key}"
        data: bytes | None = None
        if body is not None:
            headers["Content-Type"] = "application/json"
            data = json.dumps(body).encode("utf-8")
        req = urllib.request.Request(url, data=data, headers=headers, method=method)
        try:
            with _OPENER.open(req, timeout=timeout) as resp:
                raw = resp.read().decode("utf-8", errors="replace")
        except urllib.error.HTTPError as exc:
            err_body = exc.read().decode("utf-8", errors="replace")
            safe_msg = redact_secrets(err_body, self.secrets)
            raise DeployError(f"{method} {url} failed ({exc.code}): {safe_msg}") from exc
        except urllib.error.URLError as exc:
            safe_msg = redact_secrets(str(exc), self.secrets)
            raise DeployError(f"{method} {url} connection error: {safe_msg}") from exc
        return json.loads(raw) if raw.strip() else {}

    def get_instance(self, instance_id: str) -> dict[str, Any]:
        return self._request("GET", f"{API_BASE_URL}/instances/{instance_id}")

    def create_instance(self, payload: dict[str, Any]) -> dict[str, Any]:
        return self._request("POST", f"{API_BASE_URL}/instances", body=payload)

    def ensure_public_port(
        self,
        instance_id: str,
        *,
        port: int = 8088,
        prefix: str = "ncrm",
        instance_hint: dict[str, Any] | None = None,
    ) -> str:
        if isinstance(instance_hint, dict):
            try:
                return extract_public_url(instance_hint, prefix=prefix, target_port=port)
            except DeployError:
                pass
        ports_res = self._request("GET", f"{API_BASE_URL}/instances/{instance_id}/public-ports")
        if isinstance(ports_res, list):
            try:
                return extract_public_url({"id": instance_id, "public_ports": ports_res}, prefix=prefix, target_port=port)
            except DeployError:
                pass
        elif isinstance(ports_res, dict):
            try:
                return extract_public_url({"id": instance_id, **ports_res}, prefix=prefix, target_port=port)
            except DeployError:
                pass
        created = self._request(
            "POST",
            f"{API_BASE_URL}/instances/{instance_id}/public-ports",
            body={"port": port, "prefix": prefix},
        )
        if isinstance(created, dict):
            return extract_public_url(
                {"id": instance_id, "public_ports": [created], **created},
                prefix=prefix,
                target_port=port,
            )
        return f"https://{prefix}-{instance_id}.agent37.app"

    def exec_command(self, instance_id: str, command: str, *, timeout: int = 600) -> dict[str, Any]:
        res = self._request(
            "POST",
            f"{SANDBOX_BASE_URL}/instances/{instance_id}/exec",
            body={"command": command},
            use_sandbox_header=True,
            timeout=timeout,
        )
        if isinstance(res, dict) and res.get("exit_code") not in (None, 0):
            out = redact_secrets(str(res.get("stderr") or res.get("stdout") or res), self.secrets)
            raise DeployError(f"Remote command failed (exit {res.get('exit_code')}): {out[:1000]}")
        return res


def wait_for_vm_ready(client: Agent37Client, instance_id: str, *, timeout_secs: int = 240) -> dict[str, Any]:
    """Wait until the Agent37 VM accepts Docker shell commands cleanly."""
    deadline = time.monotonic() + timeout_secs
    last_err: Exception | None = None
    while time.monotonic() < deadline:
        try:
            inst = client.get_instance(instance_id)
            status = str(inst.get("status") or "").lower()
            if status in ("error", "failed", "deleted"):
                raise DeployError(f"Agent37 VM {instance_id} entered status {status!r}.")
            client.exec_command(instance_id, "docker --version >/dev/null", timeout=30)
            return inst
        except DeployError as exc:
            last_err = exc
            time.sleep(4)
    raise DeployError(f"Timed out waiting for VM {instance_id} to accept Docker commands: {last_err}")


def upload_and_deploy(
    client: Agent37Client,
    *,
    instance_id: str,
    repo_root: Path,
    public_origin: str,
    edge_port: int,
    tunnel_token: str,
) -> None:
    """Upload tracked ncrm sources, configure ~/ncrm/deploy/.env, build, and start Compose."""
    archive_bytes, sha256, file_count = build_source_archive(repo_root, strict_reject=True)
    print(f"Uploading {file_count} source files ({len(archive_bytes)} bytes compressed)...")

    client.exec_command(instance_id, "rm -f /tmp/ncrm-src.tar.gz /tmp/ncrm-src.b64")
    for idx, chunk in enumerate(chunk_base64(archive_bytes)):
        op = ">" if idx == 0 else ">>"
        client.exec_command(instance_id, f"printf '%s' {shlex.quote(chunk)} {op} /tmp/ncrm-src.b64")

    unpack_cmd = (
        "set -euo pipefail; "
        "base64 -d /tmp/ncrm-src.b64 > /tmp/ncrm-src.tar.gz; "
        f"echo {shlex.quote(sha256 + '  /tmp/ncrm-src.tar.gz')} | sha256sum -c -; "
        "mkdir -p \"$HOME/ncrm\"; "
        "tar -xzf /tmp/ncrm-src.tar.gz -C \"$HOME/ncrm\"; "
        "rm -f /tmp/ncrm-src.b64 /tmp/ncrm-src.tar.gz"
    )
    client.exec_command(instance_id, unpack_cmd)

    # Best-effort 2 GB swap so Rust release compilation does not OOM on 4 GB VMs.
    swap_cmd = (
        "set -eu; "
        "if [ \"$(free -m | awk '/^Swap:/{print $2}')\" -lt 1024 ] && [ ! -f /swapfile ]; then "
        "if [ \"$(id -u)\" -eq 0 ]; then fallocate -l 2G /swapfile && chmod 600 /swapfile && mkswap /swapfile && swapon /swapfile; "
        "else sudo -n fallocate -l 2G /swapfile && sudo -n chmod 600 /swapfile && sudo -n mkswap /swapfile && sudo -n swapon /swapfile; fi || true; "
        "fi"
    )
    client.exec_command(instance_id, swap_cmd)

    env_res = client.exec_command(
        instance_id,
        build_remote_env_bootstrap_script(
            public_origin=public_origin,
            edge_port=edge_port,
            tunnel_token=tunnel_token,
        ),
    )
    env_stdout = str(env_res.get("stdout") or "")
    has_tunnel = "HAS_TUNNEL=1" in env_stdout

    compose_prefix = (
        "DOCKER='docker'; $DOCKER info >/dev/null 2>&1 || DOCKER='sudo docker'; "
        "cd \"$HOME/ncrm\"; "
        "COMPOSE=\"$DOCKER compose -f deploy/docker-compose.yml -f deploy/docker-compose.edge.yml --env-file deploy/.env\""
    )
    print("Building Docker images sequentially on Agent37 VM (first Rust build takes several minutes)...")
    for svc in ("api", "worker", "web"):
        client.exec_command(instance_id, f"{compose_prefix}; $COMPOSE build {svc}", timeout=1800)

    profile_flag = "--profile tunnel " if has_tunnel else ""
    client.exec_command(instance_id, f"{compose_prefix}; $COMPOSE {profile_flag}up -d", timeout=300)

    health_cmd = (
        "set -eu; "
        f"HEALTH_URL=http://127.0.0.1:{edge_port}/healthz; "
        "for i in $(seq 1 30); do "
        "if python3 -c \"import urllib.request; urllib.request.urlopen('$HEALTH_URL', timeout=3).read()\" >/dev/null 2>&1; then exit 0; fi; "
        "sleep 2; "
        "done; "
        "exit 1"
    )
    client.exec_command(instance_id, health_cmd, timeout=90)


def main(argv: list[str] | None = None) -> int:
    repo_root = Path(__file__).resolve().parent.parent
    default_env_file = repo_root / "deploy" / ".env.agent37"

    parser = argparse.ArgumentParser(description="Provision and deploy ncrm to an Agent37 Ubuntu VM.")
    parser.add_argument("--env-file", type=Path, default=default_env_file)
    parser.add_argument("--region", default="")
    parser.add_argument("--cpu", type=int, default=0)
    parser.add_argument("--memory", type=int, default=0)
    parser.add_argument("--disk", type=int, default=0)
    parser.add_argument("--prefix", default="")
    parser.add_argument("--edge-port", type=int, default=0)
    parser.add_argument("--auto-sleep", choices=("true", "false"), default="")
    parser.add_argument("--dry-run", action="store_true")
    args = parser.parse_args(argv)

    file_env = parse_env_text(args.env_file.read_text(encoding="utf-8")) if args.env_file.is_file() else {}
    merged = {**file_env, **{k: v for k, v in os.environ.items() if k.startswith("AGENT37_") or k in ("PUBLIC_ORIGIN_OVERRIDE", "CLOUDFLARE_TUNNEL_TOKEN")}}

    region = args.region or merged.get("AGENT37_REGION") or "ap-south"
    cpu = args.cpu or int(merged.get("AGENT37_CPU") or 2)
    memory = args.memory or int(merged.get("AGENT37_MEMORY") or 4)
    disk = args.disk or int(merged.get("AGENT37_DISK") or 24)
    prefix = args.prefix or merged.get("AGENT37_PREFIX") or "ncrm"
    edge_port = args.edge_port or int(merged.get("AGENT37_EDGE_PORT") or 8088)
    auto_sleep_raw = (args.auto_sleep or merged.get("AGENT37_AUTO_SLEEP") or "false").lower()
    auto_sleep = auto_sleep_raw == "true"
    tunnel_token = merged.get("CLOUDFLARE_TUNNEL_TOKEN", "").strip()
    origin_override = merged.get("PUBLIC_ORIGIN_OVERRIDE", "").strip().rstrip("/")

    validate_options(region=region, cpu=cpu, memory=memory, disk=disk, prefix=prefix, edge_port=edge_port)
    payload = build_create_instance_payload(
        region=region,
        cpu=cpu,
        memory=memory,
        disk=disk,
        auto_sleep=auto_sleep,
        prefix=prefix,
        edge_port=edge_port,
    )

    if args.dry_run:
        archive_bytes, sha256, count = build_source_archive(repo_root, strict_reject=True)
        print(json.dumps({"create_payload": payload, "archive_files": count, "archive_bytes": len(archive_bytes), "sha256": sha256}, indent=2))
        return 0

    api_key = validate_api_key(merged.get("AGENT37_API_KEY", ""))
    client = Agent37Client(api_key, extra_secrets=[tunnel_token])

    instance_id = merged.get("AGENT37_INSTANCE_ID", "").strip()
    created_hint: dict[str, Any] | None = None
    if not instance_id:
        print(f"Creating Agent37 Ubuntu VM in {region} (auto_sleep={auto_sleep})...")
        created_hint = client.create_instance(payload)
        instance_id = str(created_hint.get("id") or "").strip()
        if not instance_id:
            raise DeployError("Agent37 create_instance response did not return an instance id.")
    else:
        print(f"Reusing existing Agent37 VM {instance_id}...")

    inst = wait_for_vm_ready(client, instance_id)
    placeholder_url = client.ensure_public_port(
        instance_id,
        port=edge_port,
        prefix=prefix,
        instance_hint=inst or created_hint,
    )
    public_origin = origin_override or placeholder_url

    if args.env_file.parent.is_dir():
        existing_text = args.env_file.read_text(encoding="utf-8") if args.env_file.is_file() else ""
        updated_text = upsert_env_values(
            existing_text,
            {"AGENT37_INSTANCE_ID": instance_id, "AGENT37_PUBLIC_URL": placeholder_url},
        )
        args.env_file.write_text(updated_text, encoding="utf-8")
        args.env_file.chmod(0o600)

    upload_and_deploy(
        client,
        instance_id=instance_id,
        repo_root=repo_root,
        public_origin=public_origin,
        edge_port=edge_port,
        tunnel_token=tunnel_token,
    )

    print("")
    print(f"READY: {public_origin}")
    print(f"Instance ID: {instance_id}")
    print(f"Placeholder URL: {placeholder_url}")
    print("Next step: create your first studio on the VM with:")
    print(
        f"  npx agent37 ssh {instance_id} -- 'cd ~/ncrm && docker compose -f deploy/docker-compose.yml --env-file deploy/.env exec api ncrm-admin studio create your-studio \"Your Studio\" 9876543210 \"Your Name\"'"
    )
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (ConfigError, SecurityError, DeployError) as exc:
        print(f"FAIL: {exc}", file=sys.stderr)
        raise SystemExit(1)
