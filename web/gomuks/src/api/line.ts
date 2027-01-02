/** Whether data is dear or slow here: what VH Wrappli measured (the cookie that launcher/src/line.rs reads too), or what the browser says. */
export function slowLine(): boolean {
	const line = (navigator as { connection?: { saveData?: boolean, effectiveType?: string } }).connection
	return /(?:^|; )hs-hemat=1(?:;|$)/.test(document.cookie)
		|| !!line?.saveData || ["slow-2g", "2g", "3g"].includes(line?.effectiveType ?? "")
}
