// 防主题闪烁：首帧渲染前同步设置主题，默认暗色，以 localStorage 记忆为准。
// 独立成外部脚本，避免内联 script 落在 CSP meta 之前而不受 script-src 约束。
try {
  var theme = localStorage.getItem('projecty.theme');
  document.documentElement.dataset.theme = theme === 'light' || theme === 'dark' ? theme : 'dark';
} catch (error) {
  document.documentElement.dataset.theme = 'dark';
}
