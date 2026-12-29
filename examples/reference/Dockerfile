# From the root of the repository: docker build -f examples/reference/Dockerfile .
FROM node:24-trixie-slim AS pages
WORKDIR /src/examples/reference/web
COPY examples/reference/web/package.json examples/reference/web/package-lock.json ./
RUN npm ci --ignore-scripts --no-audit --no-fund
COPY examples/reference/openapi.json ../
COPY examples/reference/web ./
RUN npm run build

FROM rust:1.101-slim-trixie AS server
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p example-reference && mkdir /secrets

# No shell, and nobody who may change anything in it but the secrets, which are a volume.
FROM gcr.io/distroless/cc-debian13:nonroot
COPY --from=server /src/target/release/example-reference /shop
COPY --from=pages /src/examples/reference/web/dist /pages
COPY --from=server --chown=nonroot:nonroot /secrets /secrets
ENV PAGES=/pages SECRETS=/secrets LISTEN=0.0.0.0:3000 LISTEN_OPERATORS=0.0.0.0:9090
EXPOSE 3000 9090
ENTRYPOINT ["/shop"]
