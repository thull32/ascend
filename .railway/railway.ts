// Railway infrastructure for Ascend, as code. `railway config plan` shows the
// diff against the live project; `railway config apply` applies it.
// Secrets are never written here: `preserve()` keeps the value set in Railway
// (set once with `railway variables --set`, see docs/RUNBOOK.md#secrets).
//
// Topology (docs/ARCHITECTURE.md#deployment):
//   ascend        API + SPA behind Railway's edge (1 replica; 2+ with PHASE_2)
//   Postgres      one primary, 50 GB volume
// With LANGUAGES:
//   builder       compiles learners' Rust and Go to WebAssembly
//                 (ops/builder/Dockerfile); its token and nothing else, no
//                 public domain; the API reaches it on the private network
//                 and runs what it returns in the grader (ADR 0007)
// With PHASE_2:
//   grader        grading service, same image, --serve-grader; no secrets,
//                 no public domain; the API reaches it on the private network
// With OBSERVABILITY:
//   prometheus    metrics (OTLP push from every replica) + SLO rules
//   alertmanager  alert routing to ALERT_WEBHOOK_URL
//   jaeger        traces (OTLP)
//   grafana       dashboards; the only observability service with a domain
//
// PHASE_2 and OBSERVABILITY are off while Ascend is invite-only and idle:
// idle, they cost about five times what the app does (Railway bills memory
// held, every minute). Turning one back on is one apply; secrets they held
// (GRADER_TOKEN, GF_SECURITY_ADMIN_PASSWORD, ALERT_WEBHOOK_URL) must be set
// again (docs/RUNBOOK.md, "Scaling back up"). LANGUAGES can be turned off the
// same way to save the builder's memory: Rust and Go exercises then answer
// "not available on this server" and everything else works.
import { bucket, defineRailway, github, image, postgres, preserve, project, ref, service, volume } from "railway/iac";

const REPO = "thull32/ascend";
// ascend.engineering becomes canonical once Railway has verified it and
// issued its certificate. Until then the Railway domains stay canonical.
// RAILWAY_PUBLIC_DOMAIN cannot be used for this: once a custom domain is
// added it names the custom domain, verified or not.
const DOMAIN_LIVE = true;
const APP_ORIGIN = DOMAIN_LIVE ? "https://ascend.engineering" : "https://ascend-production-a7ce.up.railway.app";
const GRAFANA_ORIGIN = DOMAIN_LIVE ? "https://grafana.ascend.engineering" : "https://grafana-production-d1d7.up.railway.app";
const PHASE_2 = false; // true: 2 API replicas grading through the grader service
const OBSERVABILITY = false; // true: Prometheus, Alertmanager, Jaeger and Grafana
const LANGUAGES = true; // true: the builder service, so Rust and Go exercises are graded

export default defineRailway(() => {
  const region = "us-east4-eqdc4a";
  const internal = (name: string, port: number) => `http://${name}.railway.internal:${port}`;
  // Telemetry for every app process: push to Prometheus and Jaeger.
  const telemetry: Record<string, string> = OBSERVABILITY
    ? {
        OTEL_EXPORTER_OTLP_METRICS_ENDPOINT: `${internal("prometheus", 9090)}/api/v1/otlp/v1/metrics`,
        OTEL_EXPORTER_OTLP_TRACES_ENDPOINT: `${internal("jaeger", 4318)}/v1/traces`,
        // A fifth of new traces: enough to debug with, bounded as traffic grows.
        OTEL_TRACES_SAMPLE_RATIO: "0.2",
      }
    : {};
  // Railway reports its 24-vCPU limit as the CPU count, so by default the
  // runtime starts 24 worker threads and glibc up to 8 malloc arenas per
  // core, memory that is billed whether or not anything runs on it. Two
  // workers carry far more traffic than Ascend has.
  const sized = { TOKIO_WORKER_THREADS: "2", MALLOC_ARENA_MAX: "2" };

  const db = postgres("Postgres", { region });
  db.networking = { privateNetworkEndpoint: "postgres" };
  // Volume backup schedules are not managed here (an earlier attempt used a
  // shape the engine ignored); they are set on the Postgres volume in the
  // dashboard. See
  // docs/RUNBOOK.md, "Backups".
  const dbVolume = volume("postgres-volume", {
    region,
    sizeMB: 50000,
    allowOnlineResize: true,
    alerts: { usage: { "80": {}, "95": {}, "100": {} } },
  });

  const grader = service("grader", {
    source: github(REPO, { checkSuites: true }),
    // Same image as the API, a different role: see crates/api/src/grading_service.rs.
    startCommand: "/usr/local/bin/ascend-api --serve-grader",
    replicas: { [region]: 2 },
    healthcheck: "/healthz",
    healthcheckTimeout: 120,
    env: {
      // Shared with the API, which references it. Set once in Railway.
      GRADER_TOKEN: preserve(),
      // Two concurrent runs per replica; add replicas, not slots, to scale.
      GRADER_SLOTS: "2",
      HOST: "::",
      PORT: "8080",
      LOG_JSON: "true",
      RAILWAY_DEPLOYMENT_DRAINING_SECONDS: "40",
      ...sized,
      ...telemetry,
    },
  });

  const builder = service("builder", {
    // The repository root is the build context (the Dockerfile copies the
    // workspace's crates and scripts/builder-toolchains.sh).
    source: github(REPO, { checkSuites: true }),
    build: {
      builder: "DOCKERFILE",
      dockerfilePath: "ops/builder/Dockerfile",
      // Rebuild only when something in the image changes, not for content.
      watchPatterns: ["ops/builder/**", "crates/builder/**", "scripts/builder-toolchains.sh", "Cargo.toml", "Cargo.lock"],
    },
    replicas: { [region]: 1 },
    healthcheck: "/healthz",
    healthcheckTimeout: 120,
    env: {
      // Shared with the API, which references it. Set once in Railway before
      // the first deploy: the service refuses to start without it.
      BUILDER_TOKEN: preserve(),
      // One build at a time. Toolchains run as one user, so while two builds
      // overlap, Rust's include_str! in one can read the other's in-flight
      // source through /proc/<pid>/cwd. A build takes 0.1 to 0.4 s, so one
      // slot costs little; scale with replicas, and raise this only once each
      // job runs as its own uid (or under hidepid or Landlock): ADR 0007.
      BUILDER_SLOTS: "1",
      HOST: "::",
      PORT: "8080",
      LOG_JSON: "true",
      // Fits a build in flight (30 s at most) after SIGTERM.
      RAILWAY_DEPLOYMENT_DRAINING_SECONDS: "40",
      ...sized,
      ...telemetry,
    },
  });

  // Audio editions of the lessons (MP3s and the episode manifest), uploaded by
  // scripts/audio/publish.py; the API signs short-lived URLs to them.
  const audio = bucket("audio", { region: "iad" });

  const app = service("ascend", {
    // Builds the root Dockerfile. A push to main deploys once CI passes.
    source: github(REPO, { checkSuites: true }),
    replicas: { [region]: PHASE_2 ? 2 : 1 },
    // DNS at Cloudflare, DNS only (not proxied): a proxied request would
    // reach Railway from a Cloudflare address, and X-Real-IP (rate limits)
    // would name Cloudflare instead of the learner.
    domains: ["ascend.engineering", "www.ascend.engineering"],
    // Migrations run on boot before the server binds, so a passing readiness
    // probe means the schema is current and Postgres is reachable.
    healthcheck: "/api/readyz",
    healthcheckTimeout: 120,
    env: {
      APP_ENV: "production",
      // Invite-only for now: invites are made through the operator API with
      // ADMIN_TOKEN (docs/RUNBOOK.md, "Invites").
      SIGNUPS: "invite",
      ADMIN_TOKEN: preserve(),
      PUBLIC_ORIGIN: APP_ORIGIN,
      // Old and alternate hosts 308 to the canonical one (CSRF accepts one origin).
      ...(DOMAIN_LIVE ? { REDIRECT_HOSTS: "www.ascend.engineering,ascend-production-a7ce.up.railway.app" } : {}),
      DATABASE_URL: db.env.DATABASE_URL,
      // Up to 2 replicas, and up to 4 while a deploy overlaps old and new:
      // 4 x 15 = 60 of Postgres's 100 connections, leaving room for
      // migrations and psql. Boot warns if the headroom drops below 10.
      DATABASE_POOL_MAX: "15",
      // Railway's edge sets X-Real-IP; the rate limiter trusts only that header.
      CLIENT_IP_HEADER: "x-real-ip",
      AI_MODEL: "claude-opus-5-5",
      AI_DAILY_REQUESTS: "150",
      AI_DAILY_OUTPUT_TOKENS: "120000",
      ANTHROPIC_API_KEY: preserve(),
      // Account recovery email (Resend); set both to enable it.
      RESEND_API_KEY: preserve(),
      EMAIL_FROM: preserve(),
      CONTACT_EMAIL: preserve(),
      // Push notifications for the daily reminder: a VAPID pair from
      // `ascend-api --generate-vapid-keys`; set both to enable it.
      VAPID_PUBLIC_KEY: preserve(),
      VAPID_PRIVATE_KEY: preserve(),
      VAPID_SUBJECT: preserve(),
      // The audio bucket's S3 credentials, by reference, so regenerating them
      // in Railway redeploys the API with the new ones instead of leaving a
      // stale copy (the API signs links to episodes and writes reviews with them).
      AUDIO_S3_ENDPOINT: ref(audio, "ENDPOINT"),
      AUDIO_S3_BUCKET: ref(audio, "BUCKET"),
      AUDIO_S3_ACCESS_KEY_ID: ref(audio, "ACCESS_KEY_ID"),
      AUDIO_S3_SECRET_ACCESS_KEY: ref(audio, "SECRET_ACCESS_KEY"),
      // Graded in-process unless PHASE_2: two runs at once.
      ...(PHASE_2 ? { GRADER_URL: internal("grader", 8080), GRADER_TOKEN: grader.env.GRADER_TOKEN } : { GRADER_SLOTS: "2" }),
      // Rust and Go are compiled by the builder, then run where the rest is
      // graded (in-process, or the grader with PHASE_2).
      ...(LANGUAGES ? { BUILDER_URL: internal("builder", 8080), BUILDER_TOKEN: builder.env.BUILDER_TOKEN } : {}),
      // Strict: a dangling cross-reference or malformed block fails the build.
      CONTENT_LENIENT: "0",
      // Time between SIGTERM and SIGKILL for a replaced deployment. The
      // server's own shutdown is bounded to fit inside it: 25 s for open
      // connections, then 30 s for replies still being persisted.
      RAILWAY_DEPLOYMENT_DRAINING_SECONDS: "60",
      ...sized,
      ...telemetry,
    },
  });

  // Kept while OBSERVABILITY is off, so metric history survives (a few
  // hundred MB; billed by use).
  const promData = volume("prometheus-data", { region, sizeMB: 10000, allowOnlineResize: true });
  const prometheus = service("prometheus", {
    source: github(REPO, { rootDirectory: "ops/prometheus" }),
    volumeMounts: { "/prometheus": promData },
    healthcheck: "/-/ready",
    // Railway mounts volumes owned by root; the image runs as nobody.
    env: { PORT: "9090", RAILWAY_RUN_UID: "0" },
  });

  const alertmanager = service("alertmanager", {
    source: github(REPO, { rootDirectory: "ops/alertmanager" }),
    // A Discord or Slack incoming webhook, or any Alertmanager webhook URL.
    env: { ALERT_WEBHOOK_URL: preserve(), PORT: "9093" },
    healthcheck: "/-/ready",
  });

  const jaeger = service("jaeger", {
    // Held at 2.20: 2.21 removed the v1 query API (/api/services,
    // /api/traces) that Grafana's Jaeger data source calls.
    source: image("jaegertracing/jaeger:2.20.0@sha256:46a886260e04002d8f45e213fc39063fa11a50446048fdaa64786fc0840cb9f8"),
  });

  const grafana = service("grafana", {
    source: github(REPO, { rootDirectory: "ops/grafana" }),
    healthcheck: "/api/health",
    domains: ["grafana.ascend.engineering"],
    env: {
      PORT: "3000",
      GF_SECURITY_ADMIN_PASSWORD: preserve(),
      GF_SERVER_ROOT_URL: GRAFANA_ORIGIN,
    },
  });

  return project("ascend", {
    resources: [
      db,
      dbVolume,
      app,
      audio,
      promData,
      ...(LANGUAGES ? [builder] : []),
      ...(PHASE_2 ? [grader] : []),
      ...(OBSERVABILITY ? [prometheus, alertmanager, jaeger, grafana] : []),
    ],
  });
});
