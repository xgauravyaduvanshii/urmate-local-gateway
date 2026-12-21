# Urmate Local Gateway — MIT (c) Gaurav Kumar Yadav, urmate.tech
# Multi-stage: dashboard (Node) + gateway (Rust) -> slim runtime.
#   docker build -t urmate-local-gateway .
#   docker run -p 127.0.0.1:20200:20200 -e ULG_BOOTSTRAP_TOKEN=change-me urmate-local-gateway

FROM node:22-bookworm-slim AS dashboard
WORKDIR /build/dashboard
COPY dashboard/package*.json ./
RUN npm ci --no-audit --no-fund || npm install --no-audit --no-fund
COPY dashboard/ ./
RUN npm run build

FROM rust:1-bookworm AS gateway
WORKDIR /build
COPY crates/ ./crates/
RUN cargo build --release --manifest-path crates/gateway/Cargo.toml \
 && cp crates/gateway/target/release/ulg /usr/local/bin/ulg

FROM debian:bookworm-slim AS runtime
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --system --home /home/ulg --create-home ulg
COPY --from=gateway /usr/local/bin/ulg /usr/local/bin/ulg
COPY --from=dashboard /build/dashboard/dist /usr/share/urmate-gateway/dashboard
# ^ NOTE: path kept in sync via ULG_DASHBOARD_DIR below.
ENV ULG_HOST=0.0.0.0 \
    ULG_PORT=20200 \
    ULG_CONFIG=/home/ulg/.urmate-gateway/config.json \
    ULG_DASHBOARD_DIR=/usr/share/urmate-gateway/dashboard
# ULG_BOOTSTRAP_TOKEN: set at run time; required to claim admin on first boot
# when the gateway is reachable beyond loopback. Never bake a real token in.
VOLUME ["/home/ulg/.urmate-gateway"]
EXPOSE 20200
USER ulg
HEALTHCHECK --interval=15s --timeout=3s --start-period=10s --retries=3 \
  CMD curl -fsS http://127.0.0.1:20200/healthz || exit 1
ENTRYPOINT ["ulg"]
CMD ["start"]
