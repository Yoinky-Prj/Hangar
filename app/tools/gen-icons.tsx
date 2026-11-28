// Generates app/ui/icons/lucide/*.svg and app/ui/kit/icons.slint from lucide-react, the
// package the React UI drew its icons with (same glyphs, same version: package.json here
// pins it). This folder is its own small bun package, kept only for this script:
//
//   cd app/tools; bun install; bun gen-icons.tsx
//
// The icons are the ones in ICONS below (to add one, add its lucide name and run the script).
// React renders each one exactly as the React UI did (24x24 box, stroke 2, round caps); the
// stroke colour becomes white so Slint can tint it with `colorize`.
import { readFileSync, writeFileSync, mkdirSync, rmSync } from "node:fs";
import { join, resolve } from "node:path";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import * as lucide from "lucide-react";

const root = resolve(import.meta.dir, "..", "..");
const outDir = join(root, "app", "ui", "icons", "lucide");
const slintOut = join(root, "app", "ui", "kit", "icons.slint");
const framesDir = join(root, "app", "ui", "icons", "frames");

/**
 * The lucide icons the app uses (lucide-react's names). Until the cut-over the script took them
 * from the React components' imports; these are the 48 they imported.
 */
const ICONS: string[] = [
  "Archive", "ArrowDown", "ArrowDownToLine", "ArrowLeft", "ArrowRight", "BookOpen", "Briefcase",
  "Check", "ChevronDown", "ChevronRight", "CircleArrowUp", "CircleCheck", "CircleDot", "CircleX",
  "Cloud", "CloudDownload", "Copy", "ExternalLink", "Folder", "FolderGit2", "FolderInput",
  "FolderOpen", "FolderPlus", "FolderSearch", "GitBranch", "GitBranchPlus", "GitFork", "Inbox",
  "Info", "KeyRound", "Layers", "LoaderCircle", "Lock", "LogOut", "Pencil", "Plus", "RefreshCw",
  "RotateCw", "Search", "Settings", "Settings2", "Star", "Tag", "Trash", "Undo2", "Warehouse",
  "Wrench", "X",
];

/**
 * Slint's software renderer can't rotate, so icons that the CSS spins or turns get one SVG
 * per angle (rotated around the 24x24 box's centre) and the kit's Spinner / TurnIcon pick a
 * frame. 48 frames per turn is one per 60 Hz frame at the 0.85 s spin of base.css.
 */
const FRAMES: { icon: string; name: string; from: number; to: number; step: number; note: string }[] = [
  { icon: "LoaderCircle", name: "loader-circle", from: 0, to: 352.5, step: 7.5, note: ".spin (0.85 s linear, endless)" },
  { icon: "ChevronRight", name: "chevron-right", from: 0, to: 90, step: 7.5, note: "row twisty, rotate(90deg) when open" },
  { icon: "ChevronDown", name: "chevron-down", from: 0, to: 180, step: 15, note: ".ws-switch-chev, rotate(180deg) when open" },
];

/** Hand-made glyphs in app/ui/icons/custom (window controls, brand marks, launcher logos). */
const CUSTOM: { name: string; file: string; note: string }[] = [
  { name: "hangar-mark", file: "hangar-mark.svg", note: "Brand.tsx HangarMark (one colour, tint it)" },
  { name: "github-mark", file: "github-mark.svg", note: "Launchers.tsx GitHubMark (one colour, tint it)" },
  { name: "explorer-app", file: "explorer.svg", note: "Launchers.tsx ExplorerIcon (full colour, don't tint)" },
  { name: "terminal-app", file: "terminal.svg", note: "Launchers.tsx TerminalIcon (full colour, don't tint)" },
  { name: "vscode-app", file: "vscode.svg", note: "Launchers.tsx VsCodeIcon stand-in (full colour, don't tint)" },
  { name: "win-min", file: "win-min.svg", note: "TitleBar.tsx minimize glyph (10 px)" },
  { name: "win-max", file: "win-max.svg", note: "TitleBar.tsx maximize glyph (10 px)" },
  { name: "win-restore", file: "win-restore.svg", note: "TitleBar.tsx restore glyph (10 px)" },
  { name: "win-close", file: "win-close.svg", note: "TitleBar.tsx close glyph (10 px)" },
  { name: "check-mark", file: "check-mark.svg", note: "base.css checkbox tick (clip-path polygon)" },
];

function kebab(name: string): string {
  return name
    .replace(/([a-z0-9])([A-Z])/g, "$1-$2")
    .replace(/([a-zA-Z])([0-9])/g, "$1-$2")
    .toLowerCase();
}

// 1. The names.
const names = new Set<string>(ICONS);

// 2. Render each one.
rmSync(outDir, { recursive: true, force: true });
mkdirSync(outDir, { recursive: true });
const sorted = [...names].sort((a, b) => kebab(a).localeCompare(kebab(b)));
const props: string[] = [];
for (const name of sorted) {
  const Icon = (lucide as Record<string, unknown>)[name];
  if (!Icon) throw new Error(`lucide-react has no icon ${name}`);
  let svg = renderToStaticMarkup(createElement(Icon as never, { size: 24 }));
  svg = svg
    .replace(/ class="[^"]*"/g, "")
    .replace(/ aria-hidden="true"/g, "")
    .replace(/currentColor/g, "#fff")
    .replace(/ key="[^"]*"/g, "");
  if (!svg.includes('xmlns="')) svg = svg.replace("<svg", '<svg xmlns="http://www.w3.org/2000/svg"');
  const file = `${kebab(name)}.svg`;
  writeFileSync(join(outDir, file), svg + "\n");
  props.push(`    out property <image> ${kebab(name)}: @image-url("../icons/lucide/${file}");`);
}

// 3. Rotation frames.
rmSync(framesDir, { recursive: true, force: true });
mkdirSync(framesDir, { recursive: true });
const frameProps: string[] = [];
for (const f of FRAMES) {
  if (!names.has(f.icon)) throw new Error(`frames for ${f.icon}, which isn't in ICONS`);
  const base = readFileSync(join(outDir, `${f.name}.svg`), "utf8").trim();
  const inner = base.replace(/^<svg[^>]*>/, "").replace(/<\/svg>$/, "");
  const open = base.match(/^<svg[^>]*>/)![0];
  const urls: string[] = [];
  for (let a = f.from; a <= f.to + 1e-9; a += f.step) {
    const tag = String(Math.round(a * 10)).padStart(4, "0");
    const file = `${f.name}-${tag}.svg`;
    writeFileSync(join(framesDir, file), `${open}<g transform="rotate(${a} 12 12)">${inner}</g></svg>\n`);
    urls.push(`@image-url("../icons/frames/${file}")`);
  }
  frameProps.push(
    `    // ${f.note}: ${urls.length} frames, ${f.from}..${f.to} deg in ${f.step} deg steps\n` +
      `    out property <[image]> ${f.name}-frames: [\n        ${urls.join(",\n        ")}\n    ];\n` +
      `    out property <float> ${f.name}-step: ${f.step};`,
  );
}

const version = JSON.parse(readFileSync(join(import.meta.dir, "node_modules", "lucide-react", "package.json"), "utf8")).version;
const slint = `// Generated by app/tools/gen-icons.tsx from lucide-react ${version}. Do not edit by hand:
// add the icon to ICONS in the script, then run \`bun install; bun gen-icons.tsx\` in app/tools.
//
// Use with the kit's Icon: \`Icon { source: Icons.archive; size: 14px; tint: Theme.text-muted; }\`.
// Names are lucide's kebab-case names (ArrowDownToLine -> arrow-down-to-line).

// Every icon with its name (the gallery shows them all).
export struct NamedIcon {
    name: string,
    image: image,
}

export global Icons {
    // lucide-react (${sorted.length} icons)
${props.join("\n")}

    // Rotation frames (the software renderer can't rotate; see FRAMES in the script)
${frameProps.join("\n")}

    // All of the above, for the gallery
    out property <[NamedIcon]> all: [
${[...sorted.map((n) => kebab(n)), ...CUSTOM.map((c) => c.name)].map((n) => `        { name: "${n}", image: self.${n} },`).join("\n")}
    ];

    // Hand-made glyphs (app/ui/icons/custom)
${CUSTOM.map((c) => `    // ${c.note}\n    out property <image> ${c.name}: @image-url("../icons/custom/${c.file}");`).join("\n")}
}
`;
mkdirSync(join(root, "app", "ui", "kit"), { recursive: true });
writeFileSync(slintOut, slint);
console.log(`${sorted.length} lucide icons -> ${outDir}\n${slintOut}`);
