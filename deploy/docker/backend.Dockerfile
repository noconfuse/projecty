# syntax=docker/dockerfile:1.7

# ---- 前端:纯 SPA 静态产物,由后端 axum 直接托管 ----
FROM node:22-bookworm-slim AS frontend
WORKDIR /src/frontend

# 默认国内镜像加速本地（中国）构建；CI 可传 NPM_REGISTRY=https://registry.npmjs.org/ 走官方源。
ARG NPM_REGISTRY=https://registry.npmmirror.com/
COPY frontend/package.json frontend/package-lock.json ./
RUN --mount=type=cache,target=/root/.npm \
    npm ci --no-audit --no-fund --registry="${NPM_REGISTRY}"
COPY frontend ./

# 手册正文的真源在**仓库根**，前端构建期要读它们（`src/lib/manual/pages.ts` 用 `?raw`
# 导入 `../../../../docs/manual/*.md`）。
# ⚠️ 目标路径必须是 `/src/docs/manual`（相对 WORKDIR `/src/frontend` 往上四层就是 `/src`）。
#    少了这行不是「手册缺内容」，而是前端构建阶段直接失败（模块找不到）。
COPY docs/manual /src/docs/manual

# 对外站点的绝对地址（构建期注入，供 canonical / og:url / sitemap.xml / robots.txt 用）。
# ⚠️ **demo 构建要传**：`./build.sh` 前 export VITE_SITE_URL=https://projecty.example.com
#    自托管部署**不传** —— 那就不输出 canonical/og:url（避免把 demo 域名写进部署环境）。
ARG VITE_SITE_URL=
ENV VITE_SITE_URL=${VITE_SITE_URL}

# 落地页 CARD 03「下载部署镜像」入口：公开可访问的静态直链（OSS / CDN）。
# 2026-11-17 起 ACR pull + 本站离线包两条都写死默认 → HAS_DEPLOY 恒为真、整卡恒显示；
# 本变量可显式覆盖离线包直链（换 CDN 时不用改代码）。
ARG VITE_IMAGE_DOWNLOAD_URL=
ENV VITE_IMAGE_DOWNLOAD_URL=${VITE_IMAGE_DOWNLOAD_URL}

RUN npm run build

# ---- 后端:编译 API 二进制 ----
FROM rust:1.95-bookworm AS builder
WORKDIR /src

# cargo 源可配置：本地（中国）默认 rsproxy 镜像加速；CI runner 在美国连不上
# rsproxy，必须传 CARGO_REGISTRY=official 直连 crates.io，否则 cargo fetch
# 重试 6 次全失败、镜像构建挂掉。与上面的 NPM_REGISTRY 是同一套做法。
# ⚠️ rsproxy 偶发 504（2026-11-20 实测：一批 .crate 下载同时网关超时，cargo
#    默认只重试 3 次就整个构建失败）。这里把重试次数/超时拉大，让瞬时抖动
#    自己消化掉 —— 比让用户重跑一遍十分钟的构建划算。
ARG CARGO_REGISTRY=rsproxy
RUN mkdir -p /usr/local/cargo && \
    if [ "$CARGO_REGISTRY" = "official" ]; then \
      printf '[net]\nretry = 10\ngit-fetch-with-cli = true\n\n[http]\ntimeout = 120\nlow-speed-limit = 1\n' > /usr/local/cargo/config.toml; \
    else \
      printf '[source.crates-io]\nreplace-with = "rsproxy-sparse"\n\n[source.rsproxy-sparse]\nregistry = "sparse+https://rsproxy.cn/index/"\n\n[net]\nretry = 10\ngit-fetch-with-cli = true\n\n[http]\ntimeout = 120\nlow-speed-limit = 1\n' > /usr/local/cargo/config.toml; \
    fi

# 先复制依赖描述，便于 Docker 利用依赖编译缓存。
COPY Cargo.toml Cargo.lock ./
# workspace members 含 agentd，cargo fetch 解析 workspace 时找不到它的 manifest
# 会直接失败（与网络无关）。monorepo 迁移时补了 mcp-adapter/enterprise，漏了 agentd。
COPY agentd/Cargo.toml agentd/Cargo.toml
COPY backend/Cargo.toml backend/Cargo.toml
COPY backend/entity/Cargo.toml backend/entity/Cargo.toml
COPY backend/migrations/Cargo.toml backend/migrations/Cargo.toml
# workspace 成员声明了 mcp-adapter，即使不编译 -p projecty-api 也需要能 resolve
# 同时 mcp-adapter/skills/*.md 通过 include_str! 被 backend handler 直接读取
COPY mcp-adapter/Cargo.toml mcp-adapter/Cargo.toml
# monorepo 新增的 enterprise 接缝 crate：workspace members 列了它，
# cargo 解析 workspace 时找不到 manifest 就直接失败（即使不编译它）。
COPY enterprise/Cargo.toml enterprise/Cargo.toml
COPY enterprise/src enterprise/src
# backend/src/modules/agent_skills/handlers.rs 用 include_str! 在**编译期**读
# agentd/install.sh 与 agentd/install.ps1 —— 少了任一行不是「端点缺脚本」，
# 而是 docker 构建阶段直接编译失败。
COPY agentd/install.sh agentd/install.sh
COPY agentd/install.ps1 agentd/install.ps1
# 卸载脚本同样被 handlers.rs 用 include_str! 读进来，缺一行就是编译失败。
COPY agentd/uninstall.sh agentd/uninstall.sh
COPY agentd/uninstall.ps1 agentd/uninstall.ps1
COPY mcp-adapter/src mcp-adapter/src
COPY mcp-adapter/skills mcp-adapter/skills
# 内置「产品使用手册」的正文与插图，由 backend/src/modules/wiki/manual.rs 用
# include_str! / include_bytes! 在**编译期**读入 —— 少了这一行不是「手册缺内容」，
# 而是 docker 构建阶段直接编译失败（找不到文件）。只拷 docs/manual，别整拷 docs。
COPY docs/manual docs/manual

# 复制源码后编译后端 API(migration 已作为依赖编译进二进制,启动时自动应用)。
# 缓存挂载跨构建保留 target/ 与 registry,交叉构建(QEMU 仿真)下增量重编只动改过的 crate;
# 挂载内容不进镜像层,产物需在同一 RUN 里拷出。缓存 id 按 TARGETARCH 隔离,防止混架构缓存。
ARG TARGETARCH
# Cargo feature flag,空字符串时用户构建(demo 代码被编译器完全消除);
# demo 环境构建: docker build --build-arg CARGO_FEATURES=demo ...
ARG CARGO_FEATURES=
# 版本号:release.sh 把 VERSION(vYYYY.MM.DD)作为 --build-arg 传进来,
# 后端用 env!("PROJECTY_VERSION") 在编译期读;没传时回落 "dev"。
ARG PROJECTY_VERSION=dev
# projecty 最低版本 + 是否强制升级（发布构建控制）。
# 开发期（不传 build-arg）回落 MIN=VERSION,FORCE=0 —— 只 warn 不阻塞。
ARG PROJECTY_MIN_PROJECTY_VERSION=
ARG PROJECTY_FORCE_PROJECTY_UPDATE=0
# MCP 插件不用单独的强制开关：期望版本 = PROJECTY_VERSION，适配器自己被客户端拉起时自更新。

COPY backend backend
# 先把依赖拉齐（失败就整轮重试），再编译：
#   · 下载与编译分开，504 抖动最多只耽误下载这一步，不会白编一遍；
#   · 依赖落在 BuildKit 缓存挂载里，`cargo build` 直接命中，不再访问网络。
# 缓存 id 带 CARGO_REGISTRY 后缀：rsproxy 与 official 拉到的 index 不通用，
# 混用会让切换源后仍命中旧源残留的损坏 index（CI 曾因此 cargo fetch 6 次全失败）。
RUN --mount=type=cache,id=cargo-registry-${TARGETARCH}-${CARGO_REGISTRY},target=/usr/local/cargo/registry \
    for attempt in 1 2 3 4 5 6; do \
      if cargo fetch --locked > /tmp/fetch.log 2>&1 || cargo fetch >> /tmp/fetch.log 2>&1; then exit 0; fi; \
      echo "cargo fetch 第 ${attempt} 次失败（网络抖动），$((attempt * 10)) 秒后重试"; \
      sleep $((attempt * 10)); \
    done; \
    echo "=== 依赖下载连续 6 次失败，cargo 真实错误：==="; cat /tmp/fetch.log; exit 1
RUN --mount=type=cache,id=cargo-registry-${TARGETARCH}-${CARGO_REGISTRY},target=/usr/local/cargo/registry \
    --mount=type=cache,id=cargo-target-${TARGETARCH},target=/src/target \
    PROJECTY_VERSION=${PROJECTY_VERSION} \
    PROJECTY_MIN_PROJECTY_VERSION=${PROJECTY_MIN_PROJECTY_VERSION} \
    PROJECTY_FORCE_PROJECTY_UPDATE=${PROJECTY_FORCE_PROJECTY_UPDATE} \
    PROJECTY_UPDATE_MANIFEST_URL=${PROJECTY_UPDATE_MANIFEST_URL} \
    PROJECTY_UPDATE_PUBKEY=${PROJECTY_UPDATE_PUBKEY} \
    cargo build --release -p projecty-api ${CARGO_FEATURES:+--features $CARGO_FEATURES} \
    && cp /src/target/release/projecty-api /usr/local/bin/projecty-api

# ---- 运行时:单镜像 = API + 前端静态文件 ----
FROM debian:bookworm-slim AS runtime
# 版本号要在 runtime 阶段重新声明才能用（ARG 不跨 FROM 继承）。
# 写成 OCI label 是为了排障时 `docker image inspect` 能直接看到版本，
# 不用先起容器问 /api/v1/version。
ARG PROJECTY_VERSION=dev
LABEL org.opencontainers.image.title="projecty" \
      org.opencontainers.image.version="${PROJECTY_VERSION}" \
      org.opencontainers.image.description="朴捷 Projecty 后端 API 与前端静态产物（单容器）"
RUN apt-get update \
    && apt-get install --no-install-recommends -y ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --create-home --uid 10001 projecty \
    && mkdir -p /var/lib/projecty/uploads \
    && chown -R projecty:projecty /var/lib/projecty

COPY --from=builder /usr/local/bin/projecty-api /usr/local/bin/projecty-api
COPY --from=frontend /src/frontend/build /usr/share/projecty/static

# MCP Adapter 多平台二进制（release.sh 交叉编好 4 平台放这里）。
# 后端 /api/v1/agent-skills/mcp-adapter?platform= 按平台吐对应文件。
# 直接 COPY 目录，空目录也会进镜像（无额外层体积）。
COPY deploy/docker/mcp-bin/ /opt/projecty/mcp/bin/

# 网站镜像只含后端 API、前端静态产物与 MCP 插件，不含助手二进制。

ENV PROJECTY_UPLOAD_DIR=/var/lib/projecty/uploads
ENV PROJECTY_STATIC_DIR=/usr/share/projecty/static

USER projecty
EXPOSE 8080
CMD ["/usr/local/bin/projecty-api"]
