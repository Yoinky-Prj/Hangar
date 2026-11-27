// The React start screens with a mocked Tauri backend (see react-start.html). The data
// matches the Slint app's test switches (src/areas/start/testing.rs) and the throwaway
// workspaces the comparison uses, so both sides show the same thing.
import React, { useEffect } from "react";
import ReactDOM from "react-dom/client";
import "../../../../../src/styles.css";
import { ToastProvider } from "../../../../../src/components/common";
import { TooltipLayer } from "../../../../../src/components/Tooltips";
import { CloseGuard } from "../../../../../src/components/CloseGuard";
import { EnvBlocker, Splash, StartError, WorkspacePicker } from "../../../../../src/components/StartScreens";
import { WorkspaceSetupDialog } from "../../../../../src/components/WorkspaceSetup";
import { AboutTab, UpdateDialog } from "../../../../../src/components/Update";
import { Modal } from "../../../../../src/components/common";
import { startJob } from "../../../../../src/jobs";
import type { Settings, UpdateStatus, WorkspaceSummary } from "../../../../../src/api";

const q = new URLSearchParams(location.search);
const scene = q.get("scene") ?? "landing";
const ROOT = q.get("root") ?? "C:\\Users\\Yoink\\AppData\\Local\\Temp\\claude\\1c433cb2e3e7d541\\abfb967d-eb4c-493c-9085-191f14b871aa\\scratchpad\\ws";

// ---------------------------------------------------------------- data

const LIST: WorkspaceSummary[] = [
  { path: `${ROOT}\\Main`, name: "Main", exists: true, isWorkspace: true, entryCount: 4, projects: 5 },
  { path: `${ROOT}\\Side Projects`, name: "Side projects", exists: true, isWorkspace: true, entryCount: 4, projects: 1 },
  { path: `${ROOT}\\Plain`, name: "Plain", exists: true, isWorkspace: false, entryCount: 3, projects: 0 },
  { path: `${ROOT}\\Gone`, name: "Gone", exists: false, isWorkspace: false, entryCount: 0, projects: 0 },
  {
    path: `${ROOT}\\Learning\\Deep\\Nested\\Folder\\Structure\\With\\Long\\Names\\Workspace`,
    name: "Learning sandbox with a long name",
    exists: true,
    isWorkspace: true,
    entryCount: 4,
    projects: 2,
  },
];

const NEW_NOTES = `## Highlights
- **Workspace switcher**: search every workspace from the top bar, and pick one with the arrow keys and \`Enter\`.
- Faster start: the project list shows before git status has loaded, even in workspaces with hundreds of repositories.
- New \`hangar --workspace <folder>\` launch argument, used by the jump list.

### Fixes
- Pulling a branch whose upstream was deleted no longer shows an empty error.
- The update dialog keeps its place while it downloads.

Thanks for the reports!`;

const CURRENT_NOTES = `## What's new
- Release notes now show in **Settings › About**.
- Fixed a crash when a workspace folder was renamed while Hangar was open.`;

const AVAILABLE = { version: "0.10.0", notes: NEW_NOTES, date: "2026-11-20T10:00:00Z" };

function status(): UpdateStatus {
  // update-* scenes: an installed copy with an update; about-*: as named; the rest: a
  // development build (portable, nothing waiting: no Update button)
  const kind = q.get("update") ?? (scene.startsWith("about-") ? scene.slice(6) : scene.startsWith("update-") ? "available" : "none");
  if (kind === "none") return { current: "0.1.0", currentNotes: null, currentDate: null, installed: false, available: null };
  if (kind === "available") return { current: "0.9.2", currentNotes: CURRENT_NOTES, currentDate: "2026-10-30T10:00:00Z", installed: true, available: AVAILABLE };
  if (kind === "installed" || kind === "uptodate") return { current: "0.9.2", currentNotes: null, currentDate: null, installed: true, available: null };
  return { current: "0.9.2", currentNotes: CURRENT_NOTES, currentDate: "2026-10-30T10:00:00Z", installed: false, available: null };
}

// ---------------------------------------------------------------- the mocked backend

type Cb = (e: unknown) => void;
const callbacks = new Map<number, Cb>();
const listeners = new Map<string, Set<number>>();
let nextId = 1;
let installReject: ((e: string) => void) | null = null;

function emit(event: string, payload: unknown) {
  for (const id of listeners.get(event) ?? []) callbacks.get(id)?.({ event, id, payload });
}

const list = scene === "landing-empty" ? [] : LIST;
const settings: Settings = { workspaces: list.map((w) => w.path), lastWorkspace: null, githubClientId: null } as Settings;

async function invoke(cmd: string, args: Record<string, unknown> = {}): Promise<unknown> {
  switch (cmd) {
    case "plugin:event|listen": {
      const ev = args.event as string;
      const id = args.handler as number;
      if (!listeners.has(ev)) listeners.set(ev, new Set());
      listeners.get(ev)!.add(id);
      return id;
    }
    case "plugin:event|unlisten":
      return null;
    case "list_workspaces":
      return list;
    case "get_settings":
      return settings;
    case "update_status":
      return status();
    case "check_for_update":
      return new Promise((res) => setTimeout(() => res(scene === "about-uptodate" ? null : AVAILABLE), 50));
    case "install_update":
      return new Promise((_res, rej) => {
        installReject = rej;
      });
    case "inspect_folder": {
      const p = args.path as string;
      const w = LIST.find((x) => x.path === p);
      return { exists: w?.exists ?? true, isWorkspace: w?.isWorkspace ?? false, entryCount: w?.entryCount ?? 0, name: p.split("\\").pop() };
    }
    case "forget_workspace":
      return settings;
    default:
      return null;
  }
}

(window as any).__TAURI_INTERNALS__ = {
  invoke,
  transformCallback(cb: Cb) {
    const id = nextId++;
    callbacks.set(id, cb);
    return id;
  },
  unregisterCallback(id: number) {
    callbacks.delete(id);
  },
  convertFileSrc: (p: string) => p,
  metadata: { currentWindow: { label: "main" }, currentWebview: { label: "main", windowLabel: "main" } },
};
(window as any).__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };

// ---------------------------------------------------------------- :hover as a class

/** Copies every :hover rule to `.st-hover`, so a scene can show a hovered element. */
function hoverClasses() {
  const sheet = new CSSStyleSheet();
  const out: string[] = [];
  for (const s of Array.from(document.styleSheets)) {
    let rules: CSSRuleList;
    try {
      rules = s.cssRules;
    } catch {
      continue;
    }
    const walk = (rs: CSSRuleList) => {
      for (const r of Array.from(rs)) {
        if (r instanceof CSSStyleRule && r.selectorText.includes(":hover")) {
          out.push(`${r.selectorText.replace(/:hover/g, ".st-hover")} { ${r.style.cssText} }`);
        } else if (r instanceof CSSMediaRule && matchMedia(r.conditionText).matches) {
          walk(r.cssRules);
        }
      }
    };
    walk(rules);
  }
  sheet.replaceSync(out.join("\n"));
  document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
}

// ---------------------------------------------------------------- scenes

const noop = () => {};

function Landing() {
  return <WorkspacePicker settings={settings} setSettings={noop} onOpened={noop} />;
}

/** Settings > About, in the settings dialog's frame (its nav left empty). */
function AboutFrame() {
  return (
    <Modal title="Settings" onClose={noop} width={780} tall flush>
      <div className="settings-layout">
        <nav className="settings-nav" />
        <div className="settings-pane" role="tabpanel">
          <AboutTab />
        </div>
      </div>
    </Modal>
  );
}

function Scene() {
  useEffect(() => {
    // Wait for the list (and the first frame), then act.
    const t = setTimeout(() => {
      hoverClasses();
      const rows = document.querySelectorAll<HTMLElement>(".recent-row");
      if (scene === "landing-setup") rows[2]?.click();
      if (scene === "landing-hover") rows[0]?.classList.add("st-hover");
      if (scene === "landing-hover-missing") rows[3]?.classList.add("st-hover");
      if (scene.startsWith("close")) {
        emit("tauri://close-requested", null);
        if (scene === "close-done") setTimeout(() => ends.forEach((e) => e()), 100);
      }
      if (scene.startsWith("update-") && scene !== "update-ask" && scene !== "update-jobs") {
        document.querySelector<HTMLButtonElement>(".modal-foot .btn.primary")?.click();
        setTimeout(() => {
          if (scene === "update-dl") emit("update-progress", [3774874, 9437184]);
          if (scene === "update-inst") emit("update-installing", null);
          if (scene === "update-error") installReject?.("Couldn't download the update: the connection was reset (simulated by HANGAR_TEST_INSTALL=fail).");
        }, 50);
      }
      if (scene === "about-uptodate") document.querySelector<HTMLButtonElement>(".about-hero .btn")?.click();
      if (scene === "about-installed-notes") document.querySelectorAll<HTMLButtonElement>(".segmented button")[1]?.click();
    }, 300);
    return () => clearTimeout(t);
  }, []);

  switch (scene) {
    case "splash":
      return <Splash />;
    case "error":
      return <StartError message="Couldn't read C:\Users\Someone\AppData\Roaming\io.hangar.desktop\settings.json: The process cannot access the file because it is being used by another process. (os error 32)" />;
    case "blocker":
      return (
        <EnvBlocker
          env={{
            ready: false,
            tools: [
              { name: "Credential store", found: false, path: null, required: true, note: "Windows Credential Manager isn't available, so Hangar can't keep your GitHub sign-in." },
              { name: "VS Code", found: false, path: null, required: false, note: "Optional." },
            ],
          }}
          onRetry={noop}
        />
      );
    case "setup-dialog":
      return (
        <>
          <Landing />
          <WorkspaceSetupDialog path={`${ROOT}\\Plain`} entryCount={3} onCreated={noop} onClose={noop} />
        </>
      );
    case "update-ask":
    case "update-dl":
    case "update-inst":
    case "update-error":
    case "update-jobs":
      return (
        <>
          <Landing />
          <UpdateDialog current="0.9.2" info={AVAILABLE} onClose={noop} />
        </>
      );
    default:
      if (scene.startsWith("about-"))
        return (
          <>
            <Landing />
            <AboutFrame />
          </>
        );
      return <Landing />;
  }
}

const ends: (() => void)[] = [];
if (scene.startsWith("close") || scene === "update-jobs") {
  ends.push(startJob("Cloning octo-org/hello-world", async () => undefined));
  ends.push(startJob("Fetching Main"));
}

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <ToastProvider>
      <Scene />
      <CloseGuard />
      <TooltipLayer />
    </ToastProvider>
  </React.StrictMode>,
);
