import { sveltekit } from '@sveltejs/kit/vite';
import { defineConfig } from 'vite';

export default defineConfig({
  plugins: [sveltekit()],
  server: {
    // 局域网里另一台机器（Windows 工作台）直连这台 dev server，服务器地址填 `http://<本机 LAN IP>:5173`。
    // 不写 host 时 vite 只落在 `[::1]:5173`（IPv6 环回）—— 同一网段的机器根本进不来，
    // 而 5173 的 IPv4 一旦被别的项目占走，那台机器打过去会**静默打到另一个应用**上（2026-11-07 就这么撞过一次）。
    host: true,
    // 手册正文的真源在仓库根（`docs/manual/`），不在 frontend/ 里。
    // dev server 默认只允许项目根，不放行的话 `?raw` 导入会被拒（构建期不受影响）。
    fs: { allow: ['..'] },
    proxy: {
      '/api': { target: 'http://127.0.0.1:8080', ws: true },
      '/healthz': 'http://127.0.0.1:8080'
    }
  }
});
