# Running ncrm on a server

For one Linux server (a VPS) with Docker and nginx. Everything here is in
the `deploy/` folder.

**Not yet proven on a real server.** These files were written and
checked for syntax, but the machine they were written on has no Docker,
so the images have not been built and the stack has not been started from
them. Expect to fix a detail or two on the first run; tell Claude what
the error says.

**Read this before inviting anyone:** out of the box, sign-in accounts work immediately with **Email or Phone + Password**, and transactional email links/codes + OTP fallback are written to the API's log (`EMAIL_PROVIDER=log`, `CODE_SENDER=log`). To deliver verification and password reset emails to users, configure `EMAIL_PROVIDER` (`resend`, `cloudflare`, or `smtp`) and `EMAIL_FROM` in `deploy/.env`. To also send WhatsApp OTP codes, set up "Sign-in codes over WhatsApp" below.

> **Temporary test login (REMOVE BEFORE PRODUCTION):** For quick pre-prod testing, see [docs/TEMP_TEST_CREDENTIALS.md](TEMP_TEST_CREDENTIALS.md) (`ENABLE_TEMP_TEST_ACCOUNT=false` by default — must be disabled and removed before production cutover).

## What runs

```
internet ──https──▶ nginx (host, ports 80/443)
                      │  127.0.0.1:3000
                      ▼
                  web  (dashboard, Next.js)        ┐
                      │  http://api:8080           │ Docker network,
                      ▼                            │ nothing else
                  api  (Rust)  ◀── worker (Rust)   │ published
                      │                            │
                      ▼                            │
                  postgres (volume: ncrm-pg)       ┘
```

- **nginx** is the only public listener. It ends TLS and sets
  `X-Real-IP` (overwriting anything the visitor sent).
- **web** is published on `127.0.0.1:3000` only.
- **api** has no published port. The browser never calls it; the
  dashboard's `/api` gateway does. It trusts `X-Real-IP` for rate limits
  because only our own nginx and gateway can reach it.
- **worker** runs housekeeping every few minutes (see
  `docs/ARCHITECTURE.md`, "Background jobs").
- **postgres** keeps its data in the `ncrm-pg` volume.

## First time

1. Point a DNS record (for example `app.yourstudio.in`) at the server.
2. On the server: install Docker (with the compose plugin), nginx and
   certbot, then clone the repository.
3. Settings:
   ```sh
   cp deploy/.env.example deploy/.env
   nano deploy/.env        # PUBLIC_ORIGIN, POSTGRES_PASSWORD, AUTH_SECRET
   chmod 600 deploy/.env
   ```
4. Start it:
   ```sh
   docker compose -f deploy/docker-compose.yml --env-file deploy/.env up -d --build
   docker compose -f deploy/docker-compose.yml ps        # all "healthy" / "running"
   ```
   The first build compiles Rust and takes several minutes.
5. nginx: copy `deploy/nginx.conf` to `/etc/nginx/sites-available/ncrm`,
   replace `app.example.com`, link it into `sites-enabled`, run
   `sudo certbot --nginx -d app.yourstudio.in`, then
   `sudo nginx -t && sudo systemctl reload nginx`.
6. Create the studio and its first owner using `ncrm-admin`:
   ```sh
   docker compose -f deploy/docker-compose.yml --env-file deploy/.env exec api \
     ncrm-admin studio create your-studio "Your Studio" 9876543210 "Your Name"
   ```
   Do **not** run `ncrm-dev-seed` on a server: it fills a demo studio and refuses to run with secure cookies on.
7. Open the address and enter your number. With `CODE_SENDER=log` the
   code is in
   `docker compose -f deploy/docker-compose.yml logs api | grep "sign-in code"`;
   with WhatsApp set up it arrives on your phone.

## Sign-in codes over WhatsApp

The code is sent by Meta's WhatsApp Cloud API, from a number your Meta
Business account owns. This part has been tested against a stand-in for
Meta's API, not against Meta itself: no credentials existed when it was
written. The first real send is the test.

What you need from Meta (the names of the screens change; search their
help for the term in quotes if a step has moved):

1. A Meta Business account with a "WhatsApp Business Account" and a
   phone number added to it. The number can't be in use on the normal
   WhatsApp app at the same time.
2. The number's **"Phone number ID"** (a long number shown beside it in
   the API setup page). This is `WHATSAPP_PHONE_NUMBER_ID`. It is not the
   phone number.
3. A **"System User" access token** with the
   `whatsapp_business_messaging` permission, set to never expire. This is
   `WHATSAPP_TOKEN`. Treat it like a password.
4. An approved **message template** in the *Authentication* category
   with a *Copy code* button. Name it `ncrm_sign_in_code` and create it
   in English (`en`), or put your own name and language code in
   `WHATSAPP_OTP_TEMPLATE` and `WHATSAPP_TEMPLATE_LANG`. Meta writes the
   message text for this category itself; approval usually takes minutes.

Then in `deploy/.env` set `CODE_SENDER=whatsapp` and the four
`WHATSAPP_` lines, and restart:
`docker compose -f deploy/docker-compose.yml --env-file deploy/.env up -d`.
The API refuses to start if the settings are half filled in, and says
which one is missing.

If a code doesn't arrive, the API log has a line "could not deliver
sign-in code" with Meta's error number and nothing else (never the code,
never the number's token). The common ones: 190, the token is wrong or
expired; 132001, the template name or language doesn't match an approved
template; 131026, that phone isn't on WhatsApp.

Meta charges per authentication message. The amount depends on the
country; check their current price list before a large rollout.

## The WhatsApp inbox and the bot

Parents and students write to the studio's own WhatsApp number; the
messages land in the dashboard's Inbox, and the bot answers what it can.
Like sign-in codes, this has been tested against stand-ins for Meta and
for the AI provider, not against the real services.

**Trying it with no Meta account.** Leave the `WHATSAPP_` settings empty.
Everything runs in *test mode*: nothing reaches anyone, and you play the
parent from the command line:

```sh
# locally, from the repo, with .env loaded (set -a; . ./.env; set +a)
./target/debug/ncrm-admin whatsapp say rhythm-house "60001 00000" "hi"
./target/debug/ncrm-admin whatsapp say rhythm-house "60001 00000" "2"
# with Docker
docker compose -f deploy/docker-compose.yml --env-file deploy/.env exec api \
  ncrm-admin whatsapp say <studio-slug> "<a parent's number>" "hi"
```

It prints the bot's answer, and the conversation appears in the Inbox,
where staff can reply. `say` refuses to run once `WHATSAPP_TOKEN` is set,
so it can't put made-up messages into a live inbox.

**Going live.** On top of the sign-in settings above:

1. In the Meta app's settings, copy the **"App secret"**. This is
   `WHATSAPP_APP_SECRET`.
2. Make up `WHATSAPP_VERIFY_TOKEN`: `openssl rand -hex 24`.
3. Put both in `deploy/.env` and restart. Check that
   `https://your-domain/webhooks/whatsapp` now answers 403 (closed to a
   stranger) and not 404 (switched off).
4. In the Meta app, under WhatsApp, "Configuration", set the **webhook**:
   callback URL `https://your-domain/webhooks/whatsapp`, verify token the
   string from step 2, and subscribe to the **`messages`** field. Meta
   calls the address once to check it; if that fails, the token doesn't
   match or nginx isn't passing the path (see `deploy/nginx.conf`).
5. Add each studio's number to the same WhatsApp Business Account, note
   its "Phone number ID", and tell ncrm which studio it belongs to:

   ```sh
   docker compose -f deploy/docker-compose.yml --env-file deploy/.env exec api \
     ncrm-admin whatsapp set <studio-slug> <phone-number-id> "+91 98110 00000"
   docker compose ... exec api ncrm-admin whatsapp list
   ```

   This is deliberately not in the dashboard: a studio that could set its
   own number could claim someone else's.

Things to know:

- **WhatsApp only delivers a reply within 24 hours** of the person's last
  message. The Inbox says so instead of letting you send something that
  will bounce. Writing first needs approved templates, which reminders
  will use; that isn't built yet.
- **Photos, voice notes and documents** arrive in the Inbox and download authenticated via `GET /inbox/media/{id}` once WhatsApp Cloud API is configured.
- **Meta charges** for conversations; check their price list.
- **If messages don't arrive**, the API log says why without quoting
  anyone: "a WhatsApp message arrived for a number no studio has" means
  step 5 is missing or the id is wrong. If replies stay on "Sending…",
  the worker log has Meta's error number (190: token; 131047: outside the
  24 hours; 131026: not on WhatsApp).

**The bot's AI mode.** A studio's owner chooses Menu, AI or Off in the
Inbox. AI needs `AI_API_KEY` (an Anthropic API key) in `deploy/.env`;
without it a bot set to AI answers with the menu. In AI mode, each reply
sends the provider the person's recent messages, their own students'
names, classes, fees and class credits, and the timetable. Nothing about
anyone else, and the model can't change anything. Tell the studio's
families if your privacy notice needs it. `AI_MODEL` picks the model
(default `claude-haiku-4-5`); usage is billed by the provider.

## Updating

```sh
git pull
docker compose -f deploy/docker-compose.yml --env-file deploy/.env up -d --build
```

Database migrations run when the API starts (`RUN_MIGRATIONS=1`). They
only ever add; nothing is dropped.

## Backups

The data is the `ncrm-pg` volume. Use `deploy/backup.sh` for nightly compressed
dumps with atomic writes and 14-day retention, and test restores with
`deploy/restore-drill.sh`:

```sh
./deploy/backup.sh /var/backups/ncrm
./deploy/restore-drill.sh /var/backups/ncrm/ncrm-<timestamp>.dump
```

Copy dumps off the server (e.g., encrypted S3/Backblaze bucket) and automate
the cron job cleanly on the host.

## Agent37 VM + Cloudflare Tunnel (Placeholder URL -> Custom Domain)

To deploy the full Docker Compose stack (`postgres:16`, `api`, `worker`, `web`,
plus a containerized `edge` nginx gateway) onto an **Agent37** Ubuntu KVM VM
(`type: "vm"`, default `ap-south` Mumbai, `auto_sleep: false`) with a stable
placeholder HTTPS URL (`https://ncrm-<instanceId>.agent37.app`) until your custom
domain is ready:

1. Create an API key on `https://agent37.com` and put it in the gitignored config
   file:
   ```sh
   cp deploy/agent37.env.example deploy/.env.agent37
   chmod 600 deploy/.env.agent37
   # Fill in AGENT37_API_KEY=sk_live_...
   ```
2. Preview without making network calls, then deploy live:
   ```sh
   ./deploy/agent37-deploy.sh --dry-run
   ./deploy/agent37-deploy.sh
   ```
   The deploy script packages only clean repo sources (never `.env*` secrets or
   `target/`), provisions the VM if `AGENT37_INSTANCE_ID` is empty, exposes an
   Agent37 public port on `EDGE_PORT` (`8088`), generates `POSTGRES_PASSWORD` &
   `AUTH_SECRET` on the VM if absent, sets `PUBLIC_ORIGIN`, builds images
   sequentially, and waits for `/healthz`.
3. Create your first studio over Agent37 SSH:
   ```sh
   npx agent37 ssh <instance-id> -- 'cd ~/ncrm && docker compose -f deploy/docker-compose.yml --env-file deploy/.env exec api ncrm-admin studio create your-studio "Your Studio" 9876543210 "Your Name"'
   ```
4. **Switching to your Cloudflare domain later:** Create a Cloudflare Tunnel in
   Zero Trust (`Networks -> Tunnels`) with a Public Hostname pointing at service
   `http://edge:8888`, set `PUBLIC_ORIGIN_OVERRIDE=https://ncrm.yourdomain.com`
   and `CLOUDFLARE_TUNNEL_TOKEN=...` in `deploy/.env.agent37`, and re-run
   `./deploy/agent37-deploy.sh` (or run `docker compose -f deploy/docker-compose.yml -f deploy/docker-compose.edge.yml --env-file deploy/.env --profile tunnel up -d` directly on the VM).

## Shared VPS + Cloudflare Tunnel (without touching host nginx)

If the VPS already runs other websites on ports `80`/`443`:

1. Keep `EDGE_BIND=127.0.0.1` and a free `EDGE_PORT` (default `8088`) in
   `deploy/.env`, and isolate the Compose project (`-p ncrm`).
2. Start with a temporary `trycloudflare.com` URL before buying a domain (`--profile quick-tunnel`), read the generated URL from `docker compose -p ncrm ... logs quick-tunnel`, set `PUBLIC_ORIGIN` in `deploy/.env`, and recreate `api` (`up -d --no-deps api`).
3. Once your domain is added to Cloudflare, create a Tunnel pointing to `http://edge:8888`, put `CLOUDFLARE_TUNNEL_TOKEN` + `PUBLIC_ORIGIN=https://<your-domain>` in `deploy/.env`, stop `quick-tunnel`, and start `--profile tunnel`:
   ```sh
   docker compose -p ncrm -f deploy/docker-compose.yml -f deploy/docker-compose.edge.yml --env-file deploy/.env --profile tunnel up -d
   ```

## Settings

| Variable | Where | What |
|---|---|---|
| `PUBLIC_ORIGIN` | `deploy/.env` | The dashboard's address. Requests that change anything are refused from any other origin |
| `ALLOW_SELF_SERVE_SIGNUP` | `deploy/.env` | Default `true`. Set `false` for invite-only pilot (`ncrm-admin studio create` only) |
| `ENABLE_TEMP_TEST_ACCOUNT` | `deploy/.env` | **TEMPORARY (remove before prod):** Default `false`. Set `true` in staging only to auto-seed the temp account in [docs/TEMP_TEST_CREDENTIALS.md](TEMP_TEST_CREDENTIALS.md) |
| `POSTGRES_PASSWORD` | `deploy/.env` | Database password |
| `AUTH_SECRET` | `deploy/.env` | Signs sign-in codes. Changing it cancels codes that were just sent; people already signed in stay signed in |
| `CODE_SENDER` | `deploy/.env` | `log` or `whatsapp` |
| `EMAIL_PROVIDER` | `deploy/.env` | `log` (default), `resend`, `cloudflare`, or `smtp` |
| `EMAIL_FROM` | `deploy/.env` | Sender header required for live email delivery |
| `RESEND_API_KEY` | `deploy/.env` | Needed when `EMAIL_PROVIDER=resend` |
| `CLOUDFLARE_API_TOKEN`, `CLOUDFLARE_ACCOUNT_ID` | `deploy/.env` | Needed when `EMAIL_PROVIDER=cloudflare` |
| `SMTP_HOST`, `SMTP_PORT`, `SMTP_USER`, `SMTP_PASS`, `SMTP_TLS` | `deploy/.env` | Needed when `EMAIL_PROVIDER=smtp` |
| `GOOGLE_CLIENT_ID`, `GOOGLE_CLIENT_SECRET` | `deploy/.env` | Optional Google OAuth credentials (redirect URI: `<PUBLIC_ORIGIN>/auth/google/callback`) |
| `WHATSAPP_TOKEN`, `WHATSAPP_PHONE_NUMBER_ID`, `WHATSAPP_OTP_TEMPLATE`, `WHATSAPP_TEMPLATE_LANG` | `deploy/.env` | See "Sign-in codes over WhatsApp" |
| `WORKER_INTERVAL_SECS` | `deploy/.env` | Seconds between housekeeping passes (default 300) |
| `CLOUDFLARE_TUNNEL_TOKEN` | `deploy/.env` | Optional token for `cloudflared` (`deploy/docker-compose.edge.yml --profile tunnel`) routing to `http://edge:8888` |

Cookies are `Secure` by default, so sign-in only works over https. More
settings (WhatsApp messages, Razorpay) are added to `deploy/.env.example`
as those features land; a feature whose keys are missing stays in a test mode
instead of failing.
