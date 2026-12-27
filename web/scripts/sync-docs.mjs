import { cp, mkdir, rm } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const web = path.resolve(here, "..");
const source = process.env.DOCS_SOURCE_DIR
  ? path.resolve(process.env.DOCS_SOURCE_DIR)
  : path.resolve(web, "..", "docs", "utilisateurs");
const target = path.join(web, "public", "docs", "utilisateurs");
const examplesSource = path.resolve(source, "..", "exemples");
const examplesTarget = path.join(web, "public", "docs", "exemples");

await rm(target, { recursive: true, force: true });
await rm(examplesTarget, { recursive: true, force: true });
await mkdir(path.dirname(target), { recursive: true });
await mkdir(path.dirname(examplesTarget), { recursive: true });
await cp(source, target, { recursive: true });
await cp(examplesSource, examplesTarget, { recursive: true }).catch(() => {});
console.log(`Documentation synchronisée : ${source} -> ${target}`);
