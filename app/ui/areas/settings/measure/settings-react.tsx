// Harness for settings-react.html: the real SettingsDialog with made-up data that matches the
// Slint side's preview (src/areas/settings/preview.rs) and the throwaway workspace fixture.
import { useState } from "react";
import ReactDOM from "react-dom/client";
import { mockIPC } from "@tauri-apps/api/mocks";
import { SettingsDialog, type SettingsTab } from "../../../../../src/components/SettingsDialog";
import { ToastProvider } from "../../../../../src/components/common";
import { TooltipLayer } from "../../../../../src/components/Tooltips";
import type { Account, Environment, ProjectEntry, Settings, WorkspaceConfig, WorkspaceView } from "../../../../../src/api";

const q = new URLSearchParams(location.search);

const root = q.get("root") ?? "D:\\Workspaces\\Example";
let config: WorkspaceConfig = {
  version: 1,
  name: "Test Hangar",
  createdAt: "2026-11-20T09:15:30Z",
  categories: q.has("empty")
    ? []
    : [
        { id: "cat-bots", name: "Bots", color: "#5b8def" },
        { id: "cat-tools", name: "Tools", color: "#3fb37f" },
        { id: "cat-games", name: "Games", color: "#e5a23b" },
      ],
};

function project(folder: string, section: "projects" | "reference", cats: string[] | null): ProjectEntry {
  const path = `${root}\\${section === "projects" ? "Projects" : "Reference"}\\${folder}`;
  return {
    folder,
    path,
    section,
    managed: cats !== null,
    isGit: cats !== null,
    meta: cats === null ? null : ({ version: 1, id: `id-${folder}`, section, categories: cats, source: { kind: "new" }, createdAt: "2026-11-21T10:00:00Z" } as never),
    modified: null,
  } as unknown as ProjectEntry;
}
const projects: ProjectEntry[] = [
  project("alpha", "projects", ["cat-bots", "cat-tools"]),
  project("beta", "projects", ["cat-bots"]),
  project("notes", "projects", null),
  project("gamma", "reference", []),
];

const env: Environment = {
  ready: true,
  tools: [
    { name: "Git engine", found: true, path: null, required: true, note: "Built in (libgit2 1.9.7). No Git install needed." },
    { name: "Credential store", found: true, path: null, required: false, note: "Keeps your GitHub sign-in in the system credential store." },
    {
      name: "VS Code",
      found: true,
      path: q.get("vscode") ?? "C:\\Users\\Example\\AppData\\Local\\Programs\\Microsoft VS Code\\bin\\code.cmd",
      required: false,
      note: 'Optional. Used by "Open in VS Code". Install it from code.visualstudio.com and make sure `code` is on PATH.',
    },
    { name: "Terminal", found: false, path: null, required: false, note: 'Optional. No terminal found for "Open in Terminal".' },
  ],
} as Environment;
// The machine's own terminal (the Slint side shows the real environment check).
if (q.has("term")) {
  env.tools[3] = { name: "Terminal", found: true, path: q.get("term"), required: false, note: 'Optional. "Open in Terminal" uses Windows Terminal.' } as never;
}

const in8h = new Date(Date.now() + 8 * 3600_000 + 60_000).toISOString();
const kind = q.get("account") ?? "out";
const account: Account | null | undefined =
  kind === "loading"
    ? undefined
    : kind === "device" || kind === "pat"
      ? ({
          login: "octo-hangar",
          name: "Octo Hangar",
          avatarUrl: null,
          orgs: ["Yoinky-Prj", "hangar-labs", "rust-tools"],
          scopes: kind === "pat" ? "repo, read:org" : null,
          token:
            kind === "pat"
              ? { kind: "pat", expiresAt: null, renews: false, renewUntil: null, patExpires: "2027-02-01" }
              : { kind: "device", expiresAt: in8h, renews: true, renewUntil: "2027-05-26T12:00:00Z", patExpires: null },
        } as unknown as Account)
      : null;
const accountError = kind === "error" ? "GitHub didn't accept the saved token (401 Bad credentials). Sign in again." : null;

const settings: Settings = { workspaces: [root], lastWorkspace: root, githubClientId: q.has("device") ? "Ov23liPreviewClient01" : null } as Settings;

mockIPC((cmd) => {
  switch (cmd) {
    case "update_status":
      return {
        current: "0.1.0",
        currentNotes: null,
        currentDate: null,
        installed: q.has("update"),
        available: q.has("update") ? { version: "0.9.0", notes: null, date: null } : null,
      };
    case "github_start_device":
      return { deviceCode: "preview", userCode: "WDJB-MJHT", verificationUri: "https://github.com/login/device", expiresIn: 900, interval: 3600 };
    case "github_poll_device":
      return { status: "pending" };
    case "set_github_client_id":
      return settings;
    case "plugin:event|listen":
      return 1;
    default:
      return null;
  }
});

function Harness() {
  const [ws, setWs] = useState<WorkspaceView>({ root, config });
  return (
    <SettingsDialog
      initialTab={(q.get("tab") ?? "github") as SettingsTab}
      ws={ws}
      projects={projects}
      settings={settings}
      setSettings={() => {}}
      env={env}
      account={account}
      accountError={accountError}
      setAccount={() => {}}
      onConfig={(c) => {
        config = c;
        setWs({ root, config: c });
      }}
      onRemove={async () => {}}
      onClose={() => {}}
    />
  );
}

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <ToastProvider>
    <Harness />
    <TooltipLayer />
  </ToastProvider>,
);

// Forced interactions (state the dialog keeps inside its components).
function click(sel: string, nth = 0) {
  const el = document.querySelectorAll<HTMLElement>(sel)[nth];
  el?.click();
}
function type(sel: string, text: string, nth = 0) {
  const el = document.querySelectorAll<HTMLInputElement>(sel)[nth];
  if (!el) return;
  const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!;
  set.call(el, text);
  el.dispatchEvent(new Event("input", { bubbles: true }));
}
setTimeout(() => {
  if (q.has("device")) click(".settings-pane .card .btn.primary");
  for (const act of q.getAll("act")) {
    if (act === "confirm-delete") click(".cat-row .btn.ghost", 1);
    if (act === "confirm-remove") click(".ws-remove .btn");
    if (act === "dirty") type(".cat-row .input", "Tools and scripts", 1);
  }
}, 300);
