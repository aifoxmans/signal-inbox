# 多阶段构建：前端 + Rust 后端（postgres + telegram-mtproto features）
FROM node:24-alpine AS web
WORKDIR /build/web
COPY web/package*.json ./
RUN npm ci --no-audit --no-fund
COPY web/ ./
RUN npm run build

FROM rust:1-bookworm AS server
WORKDIR /build
COPY server/ ./server/
RUN cd server && cargo build --release -j2 --features postgres,telegram-mtproto && cp target/release/signal-inbox-server /usr/local/bin/signal-inbox-server

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl postgresql-client && rm -rf /var/lib/apt/lists/*
COPY --from=server /usr/local/bin/signal-inbox-server /usr/local/bin/signal-inbox-server
# Docker CLI only (no daemon): QQ Mode-B instance manager creates NapCat
# containers via the host docker.sock mounted in compose (see DEPLOY.md
# for the root-equivalence risk and the split-agent TODO).
COPY --from=docker:27-cli /usr/local/bin/docker /usr/local/bin/docker
COPY --from=web /build/web/dist /app/web/dist
COPY migrations /app/migrations
WORKDIR /app
ENV WEB_DIST=/app/web/dist PORT=8080
EXPOSE 8080
CMD ["signal-inbox-server"]
