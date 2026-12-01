FROM node:24 AS web
WORKDIR /app/web-ui
RUN npm install --global pnpm@11.27.0
COPY web-ui/ ./
RUN pnpm install --frozen-lockfile && pnpm run build

FROM rust:latest AS builder

WORKDIR /app
COPY . .
COPY --from=web /app/web-ui/dist web-ui/dist

RUN cargo build --release -p iota-daemon

# Runtime stage
FROM debian:sid

WORKDIR /app

RUN apt-get update && apt-get install -y ca-certificates && rm -rf /var/lib/apt/lists/*

COPY --from=builder /app/target/release/iota-daemon .

RUN useradd -r -s /bin/false iota \
    && install -d -m 0700 -o iota -g iota /var/lib/iota

ENV IOTA_DATA_ROOT=/var/lib/iota
VOLUME /var/lib/iota
USER iota
EXPOSE 1984

CMD ["./iota-daemon"]
