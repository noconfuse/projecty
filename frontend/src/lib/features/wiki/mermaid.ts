/**
 * Mermaid 懒加载与渲染工具。
 * 编辑器内联预览与公开页共用;mermaid 体积大(~500KB gz),按需动态加载。
 */

type MermaidApi = typeof import('mermaid')['default'];

let loader: Promise<MermaidApi> | null = null;
let seq = 0;

function currentTheme(): 'dark' | 'default' {
	if (typeof document === 'undefined') return 'default';
	return document.documentElement.dataset.theme === 'light' ? 'default' : 'dark';
}

export function loadMermaid(): Promise<MermaidApi> {
	if (!loader) {
		loader = import('mermaid').then((mod) => {
			const mermaid = mod.default;
			mermaid.initialize({
				startOnLoad: false,
				securityLevel: 'strict',
				theme: currentTheme()
			});
			return mermaid;
		});
	}
	return loader;
}

export type MermaidResult = { svg: string } | { error: string };

/**
 * 渲染 mermaid 源码为 SVG。失败返回错误信息,不抛异常。
 * 主题在首次加载时确定,之后编辑触发的重渲染沿用(一期不做主题切换重渲染)。
 */
export async function renderMermaid(source: string): Promise<MermaidResult> {
	const mermaid = await loadMermaid();
	const id = `mermaid-${++seq}`;
	try {
		const { svg } = await mermaid.render(id, source);
		return { svg };
	} catch (err) {
		const message = err instanceof Error ? err.message : String(err);
		return { error: message.replace(/^Parse error on line \d+:\n?/i, '').trim() || '图表语法错误' };
	} finally {
		// mermaid 渲染失败时可能在 body 留下临时元素
		document.getElementById(`d${id}`)?.remove();
		document.getElementById(id)?.remove();
	}
}
