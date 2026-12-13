// Render an SVG file to a PNG with the browser Playwright already has (documents in the hub
// take PNG, JPEG, GIF or WebP pictures, not SVG):
//   node app/uat/svg-to-png.mjs <in.svg> <out.png> [width]
import { chromium } from "@playwright/test";
import fs from "node:fs";
import path from "node:path";

const [input, output, width = "1400"] = process.argv.slice(2);
const svg = fs.readFileSync(input, "utf8");
const browser = await chromium.launch();
const page = await browser.newPage({ viewport: { width: Number(width), height: 900 }, deviceScaleFactor: 2 });
await page.setContent(`<html><body style="margin:0;background:#0e131d">${svg}</body></html>`);
const el = page.locator("svg").first();
await el.evaluate((n, w) => { n.setAttribute("width", String(w)); n.removeAttribute("height"); n.style.display = "block"; }, Number(width));
fs.mkdirSync(path.dirname(output), { recursive: true });
await el.screenshot({ path: output });
await browser.close();
