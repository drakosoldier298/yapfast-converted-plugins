import { post, register, type Answer, type Batch, type Event, type RailEntry } from "@yapfast/sdk";
import type { Input } from "../../kit/input";
import manifest from "./yapfast-plugin.json?settings" with { type: "json" };
import { addUnique, removeValue } from "../../kit/helpers";
import { folders as foldersFolders, read } from "../../kit/folders";
import { Host, getStored, putStored } from "../../kit/host";
import * as ui from "../../kit/ui";

/** The folders and their open state, read from a `servers.folders` answer or a `folders_change` payload. */
type FolderInfo = {
  id: string;
  name?: string;
  servers: string[];
};
export function readFolders(entries: RailEntry[]): [FolderInfo[], string[]] {
  const folders: FolderInfo[] = [];
  const open = new Set<string>();
  for (const { folder, servers } of entries) {
    if (folder?.id == null) continue;
    if (folder.open) open.add(folder.id);
    folders.push({
      id: folder.id,
      name: folder.name,
      servers,
    });
  }
  return [folders, [...open]];
}
const host = new Host();
/** The rail's folders in order, and which are open. */
let currentFolders: FolderInfo[] = [];
let currentOpen: string[] = [];
/** The folders whose tile carries this plugin's count badge. */
let badged: string[] = [];
/** The server the open conversation is in, or none at home. */
let lastServer: string | undefined;
/** Folders this plugin is closing itself (close others), whose toggles close nothing more. */
const closing: string[] = [];
/** The custom folder order in the column: folder ids, as moved by the folder menu. */
const KEY_ORDER = "folder_order";
let currentOrder: string[] = [];
/** Folder ids only (`discord-folder:<n>`), first occurrence wins. */
function cleanFolders(raw: unknown): string[] {
  const out: string[] = [];
  if (!Array.isArray(raw)) return out;
  for (const item of raw) {
    if (typeof item !== "string") continue;
    const id = item.trim();
    if (id.startsWith("discord-folder:") && id.length > "discord-folder:".length && !out.includes(id)) {
      out.push(id);
    }
  }
  return out;
}
/** Move `id` one step toward the front (`up`) or the back. False when absent or already at that end. */
function moveIn(list: string[], id: string, up: boolean): boolean {
  const pos = list.indexOf(id);
  if (pos === -1) return false;
  if (up) {
    if (pos === 0) return false;
    [list[pos], list[pos - 1]] = [list[pos - 1], list[pos]];
  } else {
    if (pos + 1 >= list.length) return false;
    [list[pos], list[pos + 1]] = [list[pos + 1], list[pos]];
  }
  return true;
}
/** The folders in column order: the kept order restricted to the rail's folders, then the rest in rail order. */
function orderedFolders() {
  const out: FolderInfo[] = [];
  for (const id of currentOrder) {
    const folder = currentFolders.find((held) => held.id === id);
    if (folder != null) out.push(folder);
  }
  for (const folder of currentFolders) {
    if (!out.some((held) => held.id === folder.id)) out.push(folder);
  }
  return out;
}
/** Move one folder in the kept order, as its menu row asked. */
function moveFolder(folder: string, up: boolean) {
  const order = orderedFolders().map((held) => held.id);
  if (moveIn(order, folder, up)) {
    currentOrder = order;
    putStored(host, KEY_ORDER, [...order]);
    draw();
  }
}
function on(key: string) {
  return host.boolean(key);
}
function folderOf(server: string) {
  return currentFolders.find((folder) => folder.servers.some((held) => held === server));
}
function askFolders() {
  const answer = foldersFolders().ask(host, "folders");
  if (answer != null) {
    takeFolders(answer);
  }
}
function takeFolders(answer: Answer) {
  const entries = read(answer);
  if (entries != null) {
    const [folders, open] = readFolders(entries);
    currentFolders = folders;
    currentOpen = open;
    draw();
    badge();
  }
}
/** Whether the folder's face shows over its servers. */
function faces() {
  const showFolderIcon = host.string("show_folder_icon");
  if (showFolderIcon === "never") return false;
  if (showFolderIcon === "more_than_one") return currentOpen.length > 1;
  return true;
}
/** The column: every open folder's servers, in column order. */
function columnEntries() {
  const entries = [];
  const separators = on("add_separators");
  for (const folder of orderedFolders()) {
    if (!currentOpen.includes(folder.id)) continue;
    if (separators && !!entries?.length) {
      entries.push(ui.ColumnEntry.divider());
    }
    entries.push(ui.ColumnEntry.folder(folder.id));
  }
  return entries;
}
function draw() {
  if (!on("sidebar")) {
    post("ui.clear_column");
    return;
  }
  const column = {
    items: columnEntries(),
    folder_faces: faces(),
    keep_open: undefined,
  };
  post("ui.set_column", column);
}
/** The count badge on each folder's tile, as ServerFolders shows how many servers a folder holds; taken off the folders that lost it. */
function badge() {
  const wanted = on("show_count_badge") ? currentFolders.map((folder) => folder.id) : [];
  for (const gone of badged.filter((value) => !wanted.includes(value))) {
    post("ui.clear_places", {
      place: "folder",
      id: gone,
    });
  }
  for (const folder of currentFolders) {
    if (!wanted.includes(folder.id)) continue;
    post("ui.mark_place", {
      place: "folder",
      id: folder.id,
      badges: [
        {
          text: String(folder.servers.length),
          tone: "muted",
        },
      ],
      tooltip: `${folder.servers.length} server(s)`,
    });
  }
  badged = wanted;
}
function setOpen(folder: string, open: boolean) {
  if (open) {
    addUnique(currentOpen, folder);
  } else {
    removeValue(currentOpen, folder);
  }
}
function openFolder(folder: string, open: boolean) {
  if (currentOpen.includes(folder) === open) return;
  if (!open) {
    addUnique(closing, folder);
  }
  setOpen(folder, open);
  post("ui.open_folder", {
    folder,
    open,
  });
}
function closeAll() {
  const open = [...currentOpen];
  for (const folder of open) {
    openFolder(folder, false);
  }
}
/** TOGGLE_GUILD_FOLDER_EXPAND: a folder opened or closed, by the person, a theme's tree or this plugin. */
function toggled(folder: string, open: boolean) {
  setOpen(folder, open);
  if (!open) {
    removeValue(closing, folder);
  } else if (on("close_others")) {
    const others = currentOpen.filter((held) => held !== folder);
    for (const other of others) {
      openFolder(other, false);
    }
  }
  draw();
}
/** CHANNEL_SELECT: the conversation's server changed. */
function selected(server: string | undefined, dm: boolean) {
  if (server === lastServer) return;
  lastServer = server;
  if (server != null) {
    const folder = folderOf(server)?.id;
    if (folder != null) {
      const wasOpen = currentOpen.includes(folder);
      if (on("force_open") && !wasOpen) {
        openFolder(folder, true);
      }
      if (on("close_server_folder") && wasOpen) {
        openFolder(folder, false);
      }
    } else if (on("close_all_folders")) {
      closeAll();
    }
  } else if (dm && on("close_all_home_button")) {
    closeAll();
  }
  draw();
}
function handleResults(batch: Batch) {
  const answers = host.absorb(batch);
  for (const [tag, reply] of answers.replies) {
    if (tag === "folders") {
      takeFolders(reply);
    }
  }
  if (answers.touched()) {
    draw();
    badge();
  }
}
function handleEvent({ kind, payload }: Event) {
  if ("truncated" in payload) return;
  if (kind === "room_selected") {
    if (payload.start) lastServer = payload.server;
    else selected(payload.server, !!payload.dm);
  } else if (kind === "folder_toggle" && payload.folder) {
    toggled(payload.folder, payload.open);
  } else if (kind === "folders_change" && payload.entries) {
    const [folders, open] = readFolders(payload.entries);
    currentFolders = folders;
    if (payload.entries.some(({ folder }) => folder?.open != null)) currentOpen = open;
    draw();
    badge();
  }
}
register({
  activate() {
    host.load(manifest);
    host.readAll();
    currentOrder = cleanFolders(getStored(host, KEY_ORDER));
    askFolders();
    draw();
  },
  deactivate() {
    post("ui.clear_column");
    for (const folder of badged.splice(0)) {
      post("ui.clear_places", {
        place: "folder",
        id: folder,
      });
    }
  },
  input(input: Input) {
    // A click on a server or folder in the column does what the rail's
    // would. A folder menu row moves it in the column instead.
    if (input.kind === "menu") {
      if (input.action === "move_folder_up") moveFolder(input.target, true);
      else if (input.action === "move_folder_down") moveFolder(input.target, false);
    }
  },
  event(batch) {
    if (batch.results.length) handleResults(batch);
    for (const event of batch.events) handleEvent(event);
  },
});
