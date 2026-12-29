# 本番構成の SPA イメージ。dist をビルドし、nginx で配信する。

FROM docker.io/library/node:26.15.1-alpine@sha256:5f34ae846dc28d3666d2929d94301a3cf79ca946c36f467525ee869dfb171e33 AS build
WORKDIR /build
ENV CI=true

# Node.js 25 以降は Corepack が同梱されないため、packageManager の固定バージョンを直接導入する。
COPY package.json pnpm-lock.yaml pnpm-workspace.yaml ./
RUN npm install --global "$(node -p 'require("./package.json").packageManager')" \
    && pnpm install --frozen-lockfile

COPY . .
RUN pnpm build

FROM docker.io/alpine/openssl:3.5.10@sha256:f401ae0371b85a817461243aed367f9381e71189c284c8939d6f0addd97ab002 AS tls
# 検査用の自己署名証明書。本番では正規の証明書をマウントして置き換える。
RUN mkdir -p /etc/nginx/tls \
    && openssl req -x509 -nodes -newkey rsa:2048 -days 365 \
    -keyout /etc/nginx/tls/server.key \
    -out /etc/nginx/tls/server.crt \
    -subj "/CN=localhost" \
    -addext "subjectAltName=DNS:localhost,IP:127.0.0.1" \
    && chmod 600 /etc/nginx/tls/server.key

FROM docker.io/library/nginx:1.31.11-alpine@sha256:25a0ee122bb000ec1286aa01f6dd34c8e01fb1a2c730e723398c513093cdc2c8
COPY --from=tls /etc/nginx/tls/ /etc/nginx/tls/

# entrypoint が起動時に envsubst で展開し /etc/nginx/conf.d/default.conf に出力する
COPY nginx.conf.template /etc/nginx/templates/default.conf.template
COPY --from=build /build/dist /usr/share/nginx/html

EXPOSE 80 443
