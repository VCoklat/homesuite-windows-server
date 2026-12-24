#!/usr/bin/env python3
"""HomeSuite's changes to gomuks' web page, applied at build time (like patch_yarr.py).

WhatsApp-like chat list: filters (All, Unread, Groups, Starred, Archived) above the list, and in a
chat's menu Pin (m.favourite, kept on top), Star (u.starred) and Archive (u.archived, the tag the
HomeSuite Cinny used, so old archives carry over), next to gomuks' own Mute and Mark unread.
Less data: what the server sends is compressed unless turned off in the settings (gomuks has it off
unless turned on), and the notification sound (150 KB) is fetched when it is first needed.
Each change names the exact text it replaces, so a gomuks version that changed it fails loudly.
Usage: patch_gomuks.py <gomuks source folder>
"""
import os, sys

ARCHIVE_SVG = '<svg xmlns="http://www.w3.org/2000/svg" height="24px" viewBox="0 -960 960 960" width="24px" fill="#5f6368"><path d="m480-240 160-160-56-56-64 64v-168h-80v168l-64-64-56 56 160 160ZM200-640v440h560v-440H200Zm0 520q-33 0-56.5-23.5T120-200v-499q0-14 4.5-27t13.5-24l50-61q11-14 27.5-21.5T250-840h460q18 0 34.5 7.5T772-811l50 61q9 11 13.5 24t4.5 27v499q0 33-23.5 56.5T760-120H200Zm16-600h528l-34-40H250l-34 40Zm264 300Z"/></svg>\n'

FIXES = {
    "web/src/api/statestore/main.ts": [
        ("\tUnreadsSpace,\n} from \"./space.ts\"",
         "\tUnreadsSpace,\n\tGroupsSpace,\n\tStarredSpace,\n\tArchivedSpace,\n} from \"./space.ts\""),
        ("\tfavorite_order?: number\n\tlow_priority?: boolean\n}",
         "\tfavorite_order?: number\n\tlow_priority?: boolean\n\tstarred?: boolean\n\tarchived?: boolean\n}"),
        ("\t\t\tfavorite_order: favoriteTag ? (+favoriteTag.order || 0) : undefined,\n\t\t\tlow_priority: lowPriority,\n",
         "\t\t\tfavorite_order: favoriteTag ? (+favoriteTag.order || 0) : undefined,\n\t\t\tlow_priority: lowPriority,\n"
         "\t\t\tstarred: !!tags?.[\"u.starred\"],\n\t\t\tarchived: !!tags?.[\"u.archived\"],\n"),
        ("\treadonly unreadsSpace = new UnreadsSpace(this)\n\treadonly pseudoSpaces = [\n\t\tthis.spaceOrphans,\n\t\tthis.directChatsSpace,\n\t\tthis.unreadsSpace,\n\t] as const",
         "\treadonly unreadsSpace = new UnreadsSpace(this)\n\treadonly groupsSpace = new GroupsSpace()\n\treadonly starredSpace = new StarredSpace()\n"
         "\treadonly archivedSpace = new ArchivedSpace()\n\treadonly pseudoSpaces = [\n\t\tthis.spaceOrphans,\n\t\tthis.directChatsSpace,\n"
         "\t\tthis.unreadsSpace,\n\t\tthis.groupsSpace,\n\t\tthis.starredSpace,\n\t\tthis.archivedSpace,\n\t] as const"),
        # an archived chat shows only under Archived
        ("\t\t} else if (this.currentRoomListFilter && !this.currentRoomListFilter.include(entry)) {\n\t\t\treturn false\n\t\t}\n\t\treturn true",
         "\t\t} else if (this.currentRoomListFilter && !this.currentRoomListFilter.include(entry)) {\n\t\t\treturn false\n"
         "\t\t} else if (entry.archived && this.currentRoomListFilter?.id !== \"u.homesuite.archived\" && !this.currentRoomListQuery) {\n"
         "\t\t\treturn false\n\t\t}\n\t\treturn true"),
        ("\t\tif (!this.currentRoomListFilter && !this.currentRoomListQuery) {\n\t\t\treturn null\n\t\t}\n\t\treturn this.#roomListFilterFunc",
         "\t\treturn this.#roomListFilterFunc"),
    ],
    "web/src/api/statestore/space.ts": [
        ("export class SpaceEdgeStore extends Space {",
         "export class GroupsSpace extends Space {\n\tid = \"u.homesuite.groups\"\n\n\tinclude(room: RoomListEntry): boolean {\n\t\treturn !room.dm_user_id\n\t}\n}\n\n"
         "export class StarredSpace extends Space {\n\tid = \"u.homesuite.starred\"\n\n\tinclude(room: RoomListEntry): boolean {\n\t\treturn Boolean(room.starred)\n\t}\n}\n\n"
         "export class ArchivedSpace extends Space {\n\tid = \"u.homesuite.archived\"\n\n\tinclude(room: RoomListEntry): boolean {\n\t\treturn Boolean(room.archived)\n\t}\n}\n\n"
         "export class SpaceEdgeStore extends Space {"),
    ],
    "web/src/api/types/preferences/preferences.ts": [
        # compressed messages: opening the chat costs a sixth, each message a tenth
        ("\t\tdescription: \"Whether to enable bandwidth saving features. Refresh to apply changes.\",\n\t\tallowedContexts: globalDeviceSpecific,\n\t\tdefaultValue: false,",
         "\t\tdescription: \"Whether to enable bandwidth saving features. Refresh to apply changes.\",\n\t\tallowedContexts: globalDeviceSpecific,\n\t\tdefaultValue: true,"),
        # pinned chats stay on top, as in WhatsApp
        ("\t\tdescription: \"Always keep favorited rooms at the top of the room list, ignoring recent activity.\",\n\t\tallowedContexts: anyGlobalContext,\n\t\tdefaultValue: false,",
         "\t\tdescription: \"Always keep favorited rooms at the top of the room list, ignoring recent activity.\",\n\t\tallowedContexts: anyGlobalContext,\n\t\tdefaultValue: true,"),
    ],
    "web/src/App.tsx": [
        ("function makeRPCClient(): RPCClient {\n",
         "// browsers from before 2022-2023 cannot unpack it\n"
         "function canInflate(): boolean {\n\ttry {\n\t\tnew DecompressionStream(\"deflate-raw\")\n\t\treturn true\n\t} catch {\n\t\treturn false\n\t}\n}\n\n"
         "function makeRPCClient(): RPCClient {\n"),
        ("\treturn new WSClient(\"_gomuks/websocket\", prefs.low_bandwidth ?? false)",
         "\treturn new WSClient(\n\t\t\"_gomuks/websocket\",\n\t\t(prefs.low_bandwidth ?? preferences.low_bandwidth.defaultValue) && canInflate(),\n\t)"),
    ],
    "web/src/util/sound.ts": [
        ("const sounds = new Map<string, HTMLAudioElement>([\n\t[\"sounds/bright.flac\", new Audio(\"sounds/bright.flac\")],\n])",
         "const sounds = new Map<string, HTMLAudioElement>()"),
    ],
    "web/src/ui/roomlist/FakeSpace.tsx": [
        ("\tcase \"fi.mau.gomuks.space_orphans\":\n\t\treturn [\"Rooms outside spaces\", <TagIcon />]",
         "\tcase \"fi.mau.gomuks.space_orphans\":\n\t\treturn [\"Rooms outside spaces\", <TagIcon />]\n"
         "\tcase \"u.homesuite.groups\":\n\t\treturn [\"Grup\", <GroupIcon />]\n"
         "\tcase \"u.homesuite.starred\":\n\t\treturn [\"Berbintang\", <FavoriteIcon />]\n"
         "\tcase \"u.homesuite.archived\":\n\t\treturn [\"Diarsipkan\", <ArchiveIcon />]"),
        ("import HomeIcon from \"@/icons/home.svg?react\"",
         "import ArchiveIcon from \"@/icons/archive.svg?react\"\nimport FavoriteIcon from \"@/icons/favorite.svg?react\"\n"
         "import GroupIcon from \"@/icons/group.svg?react\"\nimport HomeIcon from \"@/icons/home.svg?react\""),
    ],
    "web/src/ui/roomlist/RoomList.tsx": [
        ("\t\t<div className=\"room-list\">\n",
         "\t\t<div className=\"room-list\">\n"
         "\t\t\t<div className=\"hs-filters\">\n"
         "\t\t\t\t{([[null, \"Semua\"], [client.store.unreadsSpace, \"Belum dibaca\"], [client.store.groupsSpace, \"Grup\"],\n"
         "\t\t\t\t\t[client.store.starredSpace, \"Berbintang\"], [client.store.archivedSpace, \"Diarsipkan\"]] as const).map(([f, label]) =>\n"
         "\t\t\t\t\t<button key={label} className={(space?.id ?? null) === (f?.id ?? null) ? \"active\" : \"\"}\n"
         "\t\t\t\t\t\tonClick={() => mainScreen.setSpace(f)}>{label}</button>)}\n"
         "\t\t\t</div>\n"),
    ],
    "web/src/ui/roomlist/RoomList.css": [
        ("div.room-list {\n",
         "div.room-list > div.hs-filters {\n\tposition: sticky; top: 0; z-index: 1; display: flex; flex-wrap: wrap; gap: 6px;\n"
         "\tpadding: 6px 8px; background-color: var(--room-list-background-overlay);\n\n"
         "\t> button {\n\t\tflex: none; border: none; border-radius: 16px; padding: 4px 12px; font: inherit; font-size: .875rem; cursor: pointer;\n"
         "\t\tbackground-color: var(--light-hover-color); color: var(--text-color);\n\n"
         "\t\t&.active {\n\t\t\tbackground-color: var(--primary-color); color: var(--inverted-text-color);\n\t\t}\n\t}\n}\n\n"
         "div.room-list {\n"),
    ],
    "web/src/ui/menu/RoomMenu.tsx": [
        ("import FavoriteIcon from \"@/icons/favorite.svg?react\"",
         "import ArchiveIcon from \"@/icons/archive.svg?react\"\nimport FavoriteIcon from \"@/icons/favorite.svg?react\"\n"
         "import PinIcon from \"@/icons/pin.svg?react\"\nimport UnpinIcon from \"@/icons/unpin.svg?react\""),
        ("\t\t{showFavorite ? <TagButton\n\t\t\troom={room}\n\t\t\ttag=\"m.favourite\"\n\t\t\ttaggedElem={<><UnfavoriteIcon /> Unfavorite</>}\n\t\t\tuntaggedElem={<><FavoriteIcon /> Favorite</>}\n\t\t/> : null}",
         "\t\t<TagButton room={room} tag=\"m.favourite\" taggedElem={<><UnpinIcon /> Lepas sematan</>} untaggedElem={<><PinIcon /> Sematkan</>} />\n"
         "\t\t<TagButton room={room} tag=\"u.starred\" taggedElem={<><UnfavoriteIcon /> Hapus bintang</>} untaggedElem={<><FavoriteIcon /> Bintangi</>} />\n"
         "\t\t<TagButton room={room} tag=\"u.archived\" taggedElem={<><ArchiveIcon /> Keluarkan dari arsip</>} untaggedElem={<><ArchiveIcon /> Arsipkan</>} />"),
        ("\tconst showFavorite = client.store.preferences.pin_favorites\n", ""),
        ("RoomMenu.height = 7 * 40", "RoomMenu.height = 9 * 40"),
        ("\t\t{muted ? \"Unmute\" : \"Mute\"}", "\t\t{muted ? \"Bunyikan\" : \"Bisukan\"}"),
        ("\t\tMark {read ? \"unread\" : \"read\"}", "\t\t{read ? \"Tandai belum dibaca\" : \"Tandai sudah dibaca\"}"),
    ],
}


def main(src):
    for rel, fixes in FIXES.items():
        p = os.path.join(src, *rel.split("/"))
        with open(p, encoding="utf-8", newline="") as f:
            text = f.read()
        crlf = "\r\n" in text
        text = text.replace("\r\n", "\n")
        for old, new in fixes:
            n = text.count(old)
            if n == 0 and new and new in text:
                print(f"{rel}: already patched: {new[:50]!r}")
                continue
            if n != 1:
                sys.exit(f"{rel}: expected 1 of {old[:70]!r}, found {n}; gomuks changed, update build/gomuks/patch_gomuks.py")
            text = text.replace(old, new)
        with open(p, "w", encoding="utf-8", newline="") as f:
            f.write(text.replace("\n", "\r\n") if crlf else text)
        print(f"{rel}: patched")
    icon = os.path.join(src, "web", "src", "icons", "archive.svg")
    if not os.path.exists(icon):
        with open(icon, "w", encoding="utf-8") as f:
            f.write(ARCHIVE_SVG)


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    main(sys.argv[1])
