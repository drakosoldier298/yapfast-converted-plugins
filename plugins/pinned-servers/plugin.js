// Pinned Servers — a second server bar for Yapfast (API 2 / QuickJS port of
// the API 1 Rust plugin in ./legacy-wasm/).
//
// The bar is the plugin column by the rail (`ui.set_column`, `ui.modify`).
// A pinned server *moves* out of the main rail into the bar: the plugin
// hides its rail tile (`ui.mark_place` with `hidden`, `ui.modify`) and
// draws it in the bar as the plugin's own `item` tile — the server's icon
// and name from `servers.list`, its mention count as the badge, its
// unread dot. Unpinning it (from the server's header dropdown, once open)
// clears the mark and the tile comes back in the rail.
//
// Item tiles rather than `server` entries, deliberately: a `server`
// entry only renders when the window's rail list holds that server as a
// top-level tile, which never happens for a server inside a closed
// folder — the tile simply doesn't appear. An `item` tile renders
// unconditionally, and its click (`column_click`, a gesture) opens the
// server's last or first text channel with `discord.open_room`. The cost
// is the rail's own furniture: no right-click menu on a bar tile (so
// unpin/move live in the header dropdown) and badges that refresh when
// the server list is re-read — on activation and on every room switch —
// rather than live.
//
// Pinning is menu-only, by manifest: right-click a server icon, or open
// its header dropdown, and choose *Pin to pinned bar* /
// *Unpin from pinned bar* / *Move up/down in pinned bar*. The column API
// has no drag and no reorder input, so the menu rows are the reorder
// gesture it offers.
//
// What must survive an eviction lives in storage: the pinned ids in pin
// order (`pinned`), which of them are currently hidden from the rail
// (`hidden_from_rail`), the last-open server (`current_server`), each
// pinned server's last channel (`last_rooms`), and a snapshot of
// `servers.list` (`server_snapshots`: name, icon, unread, mentions).
// The bar and the rail marks are redrawn from storage on every activation.

const KEY_PINNED = "pinned";
const KEY_HIDDEN = "hidden_from_rail";
const KEY_CURRENT = "current_server";
const KEY_LAST_ROOMS = "last_rooms";
const KEY_SNAPSHOTS = "server_snapshots";

// Deferred host calls in flight, by the call id each answer will carry.
let listCall = null;
let seedCall = null;
let openCall = null; // { call, server }

function isObj(v) {
  return v !== null && typeof v === "object" && !Array.isArray(v);
}

function isSnowflake(s) {
  return typeof s === "string" && s.length >= 5 && /^[0-9]+$/.test(s);
}

// Normalise one id as every surface sends a server: the bare guild.
function bare(id) {
  const t = String(id ?? "").trim();
  if (t.startsWith("discord:")) {
    const rest = t.slice("discord:".length);
    const cut = rest.indexOf(":");
    const head = cut === -1 ? rest : rest.slice(0, cut);
    return isSnowflake(head) ? head : t;
  }
  return t;
}

function roomParts(room) {
  if (typeof room !== "string" || !room.startsWith("discord:")) return null;
  const rest = room.slice("discord:".length);
  const cut = rest.indexOf(":");
  if (cut <= 0) return null;
  const channel = rest.slice(cut + 1);
  return { server: rest.slice(0, cut), channel: isSnowflake(channel) ? channel : null };
}

// Clean a stored pin list: bare ids only, snowflakes only, first
// occurrence wins, pin order kept.
function cleanPins(raw) {
  const out = [];
  if (!Array.isArray(raw)) return out;
  for (const item of raw) {
    if (typeof item !== "string") continue;
    const id = bare(item);
    if (isSnowflake(id) && !out.includes(id)) out.push(id);
  }
  return out;
}

function pin(pins, id) {
  const clean = bare(id);
  if (!isSnowflake(clean) || pins.includes(clean)) return false;
  pins.push(clean);
  return true;
}

function unpin(pins, id) {
  const clean = bare(id);
  const pos = pins.indexOf(clean);
  if (pos === -1) return false;
  pins.splice(pos, 1);
  return true;
}

function movePin(pins, id, up) {
  const clean = bare(id);
  const pos = pins.indexOf(clean);
  if (pos === -1) return false;
  if (up) {
    if (pos === 0) return false;
    [pins[pos], pins[pos - 1]] = [pins[pos - 1], pins[pos]];
  } else {
    if (pos + 1 >= pins.length) return false;
    [pins[pos], pins[pos + 1]] = [pins[pos + 1], pins[pos]];
  }
  return true;
}

// The server a `room_selected` event names: its payload's `server` when
// it carries one, else the room's guild; none for a DM or junk.
function serverOf(room, payload) {
  if (isObj(payload) && typeof payload.server === "string") {
    const server = bare(payload.server);
    if (isSnowflake(server)) return server;
  }
  const parts = roomParts(room);
  if (parts && isSnowflake(parts.server)) return parts.server;
  return null;
}

// A mention count as a tile badge shows it: nothing at none, the count
// up to 99, then `99+` as the rail caps its own.
function badgeText(mentions) {
  if (mentions === 0) return null;
  if (mentions >= 1 && mentions <= 99) return String(mentions);
  return "99+";
}

// How welcome a room kind is as the room a bar click opens: text first,
// then the readable kinds, then an older build's empty kind. Voice,
// stage, categories, threads and DMs never open a conversation here.
function roomRank(kind) {
  if (kind === "text") return 0;
  if (kind === "announcement") return 1;
  if (kind === "forum" || kind === "media" || kind === "rules") return 2;
  if (kind === "") return 3;
  return null;
}

// One room out of a `rooms.list`-shaped answer: its full room id and
// how welcome it is to open, for `server` only.
function roomCandidate(value, server) {
  if (!isObj(value)) return null;
  const roomOf = typeof value.server === "string" ? bare(value.server) : null;
  if (roomOf !== server) return null;
  if (value.dm === true) return null;
  const rank = roomRank(typeof value.kind === "string" ? value.kind : "");
  if (rank === null) return null;
  const raw = value.id;
  if (typeof raw !== "string") return null;
  let full;
  if (raw.startsWith("discord:")) full = raw;
  else if (isSnowflake(raw)) full = `discord:${server}:${raw}`;
  else return null;
  return [rank, full];
}

// The room a click on `server`'s tile opens: the best-ranked readable
// room `rooms.list` offers for it, first at equal rank.
function pickRoom(value, server) {
  if (!Array.isArray(value)) return null;
  let best = null;
  for (const room of value) {
    const hit = roomCandidate(room, server);
    if (hit && (best === null || hit[0] < best[0])) best = hit;
  }
  return best ? best[1] : null;
}

// A seed of first-readable-room per server, for tiles never opened yet.
function seedRooms(value) {
  const best = {};
  if (!Array.isArray(value)) return best;
  for (const room of value) {
    if (!isObj(room) || typeof room.server !== "string") continue;
    const server = bare(room.server);
    const hit = roomCandidate(room, server);
    if (!hit) continue;
    const have = best[server];
    if (!have || hit[0] < have[0]) best[server] = hit;
  }
  const out = {};
  for (const [server, [, id]] of Object.entries(best)) out[server] = id;
  return out;
}

// A count out of a `servers.list` entry, as a number or a boolean.
function countOf(value) {
  if (typeof value === "number" && Number.isFinite(value)) return Math.max(0, Math.floor(value));
  return value === true ? 1 : 0;
}

// Server snapshots out of a `servers.list` answer: id, name, icon,
// unread and mentions per entry, tolerating extra or missing fields.
function snapshotsFromList(value) {
  const out = {};
  if (!Array.isArray(value)) return out;
  for (const entry of value) {
    if (!isObj(entry)) continue;
    const rawId = typeof entry.id === "string" ? entry.id : entry.server;
    if (typeof rawId !== "string") continue;
    const id = bare(rawId);
    if (!isSnowflake(id)) continue;
    out[id] = {
      name: typeof entry.name === "string" ? entry.name : "",
      icon:
        typeof entry.icon === "string" && entry.icon.startsWith("https://")
          ? entry.icon
          : null,
      unread: countOf(entry.unread) > 0,
      mentions: countOf(entry.mentions),
    };
  }
  return out;
}

// --- storage -----------------------------------------------------------------

function storeGet(key) {
  const a = yapfast.call("storage.get", { key });
  return a !== "unsupported" && a && "ok" in a ? a.ok : null;
}
function storeSet(key, value) {
  yapfast.call("storage.set", { key, value });
}
function storeDelete(key) {
  yapfast.call("storage.delete", { key });
}
function readObj(key) {
  const v = storeGet(key);
  return isObj(v) ? v : {};
}

function readPins() {
  return cleanPins(storeGet(KEY_PINNED));
}
function savePins(pins) {
  storeSet(KEY_PINNED, pins);
}
function readHidden() {
  return cleanPins(storeGet(KEY_HIDDEN));
}
function readCurrent() {
  const v = storeGet(KEY_CURRENT);
  return isSnowflake(v) ? v : null;
}
function readSnapshots() {
  return readObj(KEY_SNAPSHOTS);
}
function readLastRooms() {
  return readObj(KEY_LAST_ROOMS);
}

function rememberRoom(server, room) {
  if (!server || !room) return;
  const last = readLastRooms();
  if (last[server] === room) return;
  last[server] = room;
  storeSet(KEY_LAST_ROOMS, last);
}

// A server's display label for a tile or toast: its snapshot's name,
// else its id.
function labelFor(id, snaps) {
  const snap = snaps[id];
  return snap && typeof snap.name === "string" && snap.name !== "" ? snap.name : id;
}

function toast(text) {
  yapfast.call("ui.toast", { text, icon: "pin" });
}

// --- the bar and the rail marks ----------------------------------------------

// Hide exactly the pinned servers on the main rail, and take back the
// marks of any since unpinned. Re-sent on every draw, so an activation
// after the plugin was turned off (which took its marks with it) still
// ends with the right tiles hidden; the stored set is only the record
// of what to clear when a server leaves the bar.
function syncHidden(pins) {
  for (const id of pins) {
    yapfast.call("ui.mark_place", { place: "server", id, hidden: true });
  }
  for (const id of readHidden()) {
    if (!pins.includes(id)) {
      yapfast.call("ui.clear_places", { place: "server", id });
    }
  }
  storeSet(KEY_HIDDEN, pins);
}

// Draw the bar from storage: one `item` tile per pin, in pin order,
// with that server's icon, name, badge and dot from the last snapshot.
// With nothing pinned the column is cleared, so it takes no room.
function draw() {
  const pins = readPins();
  syncHidden(pins);
  if (pins.length === 0) {
    yapfast.call("ui.clear_column", {});
    return;
  }
  const current = readCurrent();
  const snaps = readSnapshots();
  const items = pins.map((id) => {
    const snap = isObj(snaps[id]) ? snaps[id] : null;
    const label = labelFor(id, snaps);
    const entry = { kind: "item", id, label, tooltip: label };
    if (snap && typeof snap.icon === "string") entry.icon = snap.icon;
    const badge = snap ? badgeText(countOf(snap.mentions)) : null;
    if (badge !== null) entry.badge = badge;
    if (snap && snap.unread === true) entry.unread = true;
    if (current === id) entry.selected = true;
    return entry;
  });
  yapfast.call("ui.set_column", { items, keep_open: false });
}

// Refresh the snapshot cache from `servers.list`. The call may answer
// at once or later; either way it only decorates tiles — pinning needs
// nothing but the id.
function kickSnapshot() {
  if (listCall !== null) return;
  const a = yapfast.call("servers.list", {});
  if (a !== "unsupported" && a && "ok" in a) {
    storeSnapshots(a.ok);
  } else if (a !== "unsupported" && a && "pending" in a) {
    const call = Number(a.pending.tag);
    listCall = Number.isNaN(call) ? null : call;
  }
}

function storeSnapshots(value) {
  const snaps = snapshotsFromList(value);
  if (Object.keys(snaps).length === 0) return;
  storeSet(KEY_SNAPSHOTS, snaps);
  draw();
}

// Seed first-channel-per-server from `rooms.list`, for tiles whose
// server has not been opened since the plugin started. Never
// overwrites a room the person actually visited.
function kickSeed() {
  if (seedCall !== null) return;
  const a = yapfast.call("rooms.list", { limit: 200 });
  if (a !== "unsupported" && a && "ok" in a) {
    mergeSeed(a.ok);
  } else if (a !== "unsupported" && a && "pending" in a) {
    const call = Number(a.pending.tag);
    seedCall = Number.isNaN(call) ? null : call;
  }
}

function mergeSeed(value) {
  const seeds = seedRooms(value);
  if (Object.keys(seeds).length === 0) return;
  const last = readLastRooms();
  let changed = false;
  for (const [server, room] of Object.entries(seeds)) {
    if (!(server in last)) {
      last[server] = room;
      changed = true;
    }
  }
  if (changed) storeSet(KEY_LAST_ROOMS, last);
}

// Open `room` as a click on its tile does. The click behind the item
// is the gesture `discord.open_room` needs; a deferred answer (busy
// host) is tried once more from the result, still inside that gesture.
function openRoomNow(room, server) {
  const a = yapfast.call("discord.open_room", { room });
  if (a !== "unsupported" && a && "ok" in a) {
    rememberRoom(server, room);
  } else if (a !== "unsupported" && a && "denied" in a) {
    toast(`Couldn't open ${labelFor(server, readSnapshots())}: ${a.denied.reason}`);
  }
}

// A click on `server`'s tile: open its last channel, or look one up.
function openPinned(server) {
  const room = readLastRooms()[server];
  if (typeof room === "string") {
    openRoomNow(room, server);
    return;
  }
  const a = yapfast.call("rooms.list", { limit: 200 });
  if (a !== "unsupported" && a && "ok" in a) {
    const picked = pickRoom(a.ok, server);
    if (picked !== null) openRoomNow(picked, server);
    else toast(`No readable channel found for ${labelFor(server, readSnapshots())} yet`);
  } else if (a !== "unsupported" && a && "pending" in a) {
    const call = Number(a.pending.tag);
    if (!Number.isNaN(call)) openCall = { call, server };
  }
}

// One menu choice: pin, unpin, or reorder, then redraw and say what
// happened. The manifest's rows are fixed labels, so both pin and
// unpin always show; choosing the one that changes nothing says so.
function applyMenu(action, id) {
  const pins = readPins();
  const label = labelFor(id, readSnapshots());
  let message;
  if (action === "pin_server") {
    message = pin(pins, id)
      ? `Pinned ${label} to the pinned bar`
      : `${label} is already in the pinned bar`;
  } else if (action === "unpin_server") {
    message = unpin(pins, id)
      ? `Unpinned ${label} from the pinned bar`
      : `${label} is not in the pinned bar`;
  } else if (action === "move_up" || action === "move_down") {
    const up = action === "move_up";
    if (!pins.includes(bare(id))) {
      message = `${label} is not in the pinned bar — pin it first`;
    } else if (movePin(pins, id, up)) {
      message = `Moved ${label} ${up ? "up" : "down"} in the pinned bar`;
    } else {
      message = `${label} is already at the ${up ? "top" : "bottom"} of the pinned bar`;
    }
  } else {
    return;
  }
  savePins(pins);
  draw();
  toast(message);
}

// A server left the account: take it out of the bar, the snapshots and
// the room memory. The redraw takes its rail mark back with it.
function forgetServer(payload) {
  if (!isObj(payload) || typeof payload.server !== "string") return;
  const server = bare(payload.server);
  const pins = readPins();
  const wasPinned = unpin(pins, server);
  if (wasPinned) savePins(pins);
  const snaps = readSnapshots();
  if (server in snaps) {
    delete snaps[server];
    storeSet(KEY_SNAPSHOTS, snaps);
  }
  const last = readLastRooms();
  if (server in last) {
    delete last[server];
    storeSet(KEY_LAST_ROOMS, last);
  }
  if (readCurrent() === server) storeDelete(KEY_CURRENT);
  if (wasPinned) draw();
}

yapfast.register({
  activate() {
    // The bar and the rail marks are redrawn from storage on every
    // activation, including the one that follows an eviction — and
    // the one after the plugin was turned off, which took its marks
    // with it.
    draw();
    kickSnapshot();
    kickSeed();
  },

  event(batch) {
    if (Array.isArray(batch.results)) {
      for (const result of batch.results) {
        const answer = result.answer;
        const okValue =
          answer !== "unsupported" && answer && "ok" in answer ? answer.ok : undefined;
        if (listCall !== null && result.call === listCall) {
          listCall = null;
          if (okValue !== undefined) storeSnapshots(okValue);
        } else if (seedCall !== null && result.call === seedCall) {
          seedCall = null;
          if (okValue !== undefined) mergeSeed(okValue);
        } else if (openCall !== null && result.call === openCall.call) {
          const server = openCall.server;
          openCall = null;
          if (okValue !== undefined) {
            const picked = pickRoom(okValue, server);
            if (picked !== null) openRoomNow(picked, server);
            else {
              toast(
                `No readable channel found for ${labelFor(server, readSnapshots())} yet`,
              );
            }
          }
        }
      }
    }
    if (!Array.isArray(batch.events)) return;
    for (const event of batch.events) {
      if (event.kind === "room_selected") {
        const server = serverOf(event.room, event.payload);
        if (server === null) continue;
        const room =
          typeof event.room === "string"
            ? event.room
            : isObj(event.payload) && typeof event.payload.id === "string"
              ? event.payload.id
              : null;
        if (room !== null) rememberRoom(server, room);
        if (readCurrent() !== server) storeSet(KEY_CURRENT, server);
        // Badges follow the switch: the opened server's mentions
        // clear, others' counts are re-read with the snapshot.
        kickSnapshot();
        draw();
      } else if (event.kind === "account_ready") {
        kickSnapshot();
        kickSeed();
      } else if (event.kind === "server_join") {
        kickSnapshot();
      } else if (event.kind === "server_remove") {
        forgetServer(event.payload);
      }
    }
  },

  input(input) {
    if (input.kind === "menu") {
      const id = bare(typeof input.target === "string" ? input.target : "");
      if (!isSnowflake(id)) return;
      applyMenu(input.action, id);
    } else if (input.kind === "column_click" && input.entry === "item") {
      const server = bare(typeof input.id === "string" ? input.id : "");
      if (isSnowflake(server)) openPinned(server);
    }
  },
});
