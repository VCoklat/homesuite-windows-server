// Writes homesuite-sw.js with the names of the files that the page starts with.
import crypto from "crypto"
import fs from "fs"
import type { Plugin } from "vite"

const homesuitePlugin: Plugin = {
	name: "homesuite-sw",
	closeBundle() {
		const page = fs.readFileSync("./dist/index.html", "utf-8")
		const parts = [...new Set(page.matchAll(/(?:src|href)="(?:\.\/)?(assets\/[^"]+)"/g).map(match => match[1]))]
		const worker = fs.readFileSync("./homesuite-sw.js", "utf-8")
		const version = crypto.createHash("sha256").update(page).update(worker).digest("hex").slice(0, 12)
		fs.writeFileSync("./dist/homesuite-sw.js",
			worker.replace("__VERSION__", version).replace("__PARTS__", JSON.stringify(parts)))
	},
}

export default homesuitePlugin
