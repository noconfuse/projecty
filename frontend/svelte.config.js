import adapter from '@sveltejs/adapter-static';

const config = {
  kit: {
    // 纯 SPA:静态产物由后端 axum 直接托管(ServeDir + index.html 兜底),
    // 无 node 服务端,也就没有 CSRF 面(Bearer 头鉴权、无 cookie)。
    adapter: adapter({ fallback: 'index.html' }),
    prerender: {
      // 手册正文里的图片是 /api/v1/wiki/manual-assets/<name>（后端运行时提供），
      // prerender 时后端不在，404 属正常 —— 跳过它们，别让构建炸掉。
      handleHttpError: ({ path }) => (path.startsWith('/api/') ? 'ignore' : 'fail')
    },
    // CSP 走构建期 hash：纯静态托管没有 node 服务端下发响应头，SvelteKit 会为
    // app.html 的防闪烁脚本和自身 hydration 脚本算 sha256，注入 <meta http-equiv>。
    // 刻意的两处取舍：
    //   - 不设 frame-ancestors：agentd 内置浏览器用 iframe 嵌本页面，设了会打断它
    //     （与不加 X-Frame-Options 同理）；meta 本身也不支持该指令。
    //   - style-src 留 unsafe-inline：Svelte 的 style 属性与 transition 注入的
    //     <style> 无法逐一 hash；防 XSS 的核心是 script-src 严格（无 inline/eval）。
    csp: {
      mode: 'hash',
      directives: {
        'default-src': ['self'],
        'script-src': ['self'],
        'style-src': ['self', 'unsafe-inline'],
        'img-src': ['self', 'data:', 'blob:', 'https:'],
        'font-src': ['self', 'data:'],
        'connect-src': ['self', 'ws:', 'wss:'],
        'media-src': ['self', 'blob:', 'data:'],
        'frame-src': ['self', 'blob:', 'data:'],
        'object-src': ['none'],
        'base-uri': ['self'],
        'form-action': ['self']
      }
    }
  }
};

export default config;
