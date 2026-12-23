# Better Folders

> **Early development:** this ported plugin is very early, wasnt fully quality checked, and its looks and settings will be overhauled.

Shows the servers of an open folder in a column of their own beside the server rail, with the folder's icon over them and the rail's own unread dots and mention counts, and adds the folder tweaks: close the other folders when one opens, open a server's folder as you switch to it, close it as you pick a server, close them all when you leave for a server outside any or go home, and a badge with how many servers a folder holds. Right-click a folder to move it up or down in the column; the order is kept. A port of BetterFolders (Vencord, Equicord) and ServerFolders (BetterDiscord).

**Port of** [BetterFolders](https://github.com/Vendicated/Vencord/tree/ff5810de5ac334c912321d7528d6d923d28c2db5/src/plugins/betterFolders) (Vencord, by juby, AutumnVN, Nuckyz, GPL-3.0-or-later); [BetterFolders](https://github.com/Zerthox/BetterDiscord-Plugins/blob/7c5f6e4ad7cada88974885daf2bfaedae2658a73/dist/bd/BetterFolders.plugin.js) (BetterDiscord, by Zerthox, see the original); [ServerFolders](https://github.com/mwittrien/BetterDiscordAddons/blob/6ed9174ed6d6e8d4938f0c927663c2156c0d11c8/Plugins/ServerFolders/ServerFolders.plugin.js) (BetterDiscord, by DevilBro, see the original). Re-implemented from the original's behaviour; no code of it is used.

## Settings

| Setting | |
| --- | --- |
| The folder column | heading |
| Show an open folder's servers in a column of their own | Switch, on by default. Beside the server rail, where the folder stays closed; off, folders open in the rail as usual. |
| Show the folder's icon over its servers | Never / Always / With two or more open (default: Always). Over its servers in the column: always, never, or only while more than one folder is open. |
| A line between the servers of different folders | Switch, on by default |
| A badge with how many servers a folder holds | Switch, on by default. On the folder's tile in the rail. |
| Opening and closing | heading |
| Close the other folders when a folder opens | Switch, off by default |
| Open a server's folder when you switch to the server | Switch, off by default |
| Close the folder when you pick a server in it | Switch, off by default |
| Close all folders when you pick a server outside any | Switch, off by default |
| Close all folders when you go home | Switch, off by default. Home is the DM list, where the home button leads. |

## Permissions

- `servers.read`: reads server details
- `ui.modify`: can change Yapfast's interface
- `storage`: keeps its own data

## What differs from the original

- The folder column is Yapfast's own (ui.set_column, host round 21): the window draws an open folder's face and its servers beside the rail with the rail's own tiles, dots and mention counts, and keeps the folder closed in the rail, as the original renders a second guilds bar for the expanded folders. The plugin hears each folder toggle (folder_toggle) and lists the open folders.
- Opening and closing folders goes through ui.open_folder, as the person's click would: close others, force open, close the server's folder, close all (a server outside any folder) and close all when going home follow the original's flux handlers; 'home' is the DM list, where Yapfast's home button leads.
- Not ported: the sidebar animation (Yapfast's motion is the theme's) and 'keep icons' (Yapfast's closed folder tile always shows its servers' icons, which is the original's keepIcons on). BetterDiscord's folder background is the column's own folder strip.
- BetterDiscord's ServerFolders: the extra column is this plugin's column, its separators are lines between folders, its folder icon is the folder's face, and its server count badge marks the folder's tile in the rail.
- Local tweak: a folder's right-click menu moves it up or down in the column and the order is kept in storage. Yapfast's column entries do not drag and there is no reorder input for them yet (yapfast/yapfast#685), so the menu rows are the reorder gesture.
