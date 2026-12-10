# 多阶段构建：前端 + Rust 后端（postgres feature）
FROM node:24-alpine AS web
WORKDIR /build/web
COPY web/package*.json ./
RUN npm install --no-audit --no-fund
COPY web/ ./
RUN npm run build

FROM rust:1-bookworm AS server
WORKDIR /build
COPY server/ ./server/
RUN cd server && cargo build --release -j2 --features postgres && cp target/release/signal-inbox-server /usr/local/bin/ 2>/dev/null || cp target/release/*server* /usr/local/bin/signal-inbox-server

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl && rm -rf /var/lib/apt/lists/*
COPY --from=server /usr/local/bin/signal-inbox-server /usr/local/bin/signal-inbox-server
COPY --from=web /build/web/dist /app/web/dist
COPY migrations /app/migrations
WORKDIR /app
ENV WEB_DIST=/app/web/dist PORT=8080
EXPOSE 8080
CMD ["signal-inbox-server"]
