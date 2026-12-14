# botw-mcp

*An MCP server for reading and editing the data files of The Legend of Zelda:
Breath of the Wild.*

## ⚠️🛑🚨 VIBE-CODED SLOP WARNING 🚨🛑⚠️

This software is **almost entirely** produced by LLMs. As I have long said, AI agents are very curious tools: it's like having a highly talented assistant with ADD and substance abuse issues. So why do I use them? Well, they can accomplish quite a bit, even if poorly, and my condition of life no longer permits me quite so much time for involved programming projects as I once had. In particular, I have an excellent wife, seven children, several chickens (fewer every week, though), and an honestly-more-than-full-time job as a humanities teacher at a classical Christian school. I love this life and render thanks to God for it daily, but it does put limits on how much code I can crank out.

Thus, clankers to the rescue. They can do an awful lot in the time it would take for me to research and implement new projects on my own. I can't say the quality is great (not that the quality of my own work has always been stellar; just look at [BCML](https://github.com/NiceneNerd/BCML)), but I can say that I usually know enough about what's going on to make sure it's not a **complete** mess.

Do be suspicious of this work. Feel free to add human review. You don't have to trust the clankers. My only assurance is that, if I bothered posting a README, it probably means the output was good enough to satisfy my own daily use.

## Why?

Breath of the Wild modding has a long command-line tradition — the early Python
scripts, packers and unpackers — and plenty of GUIs today (UKMM and friends),
plus CLI mod builders such as Hyrule-Builder. What no existing tool offers is
an interface an AI agent can drive unaided: a CLI prints prose for a person,
and a GUI needs a person at the wheel.

`botw-mcp` is that interface. It speaks the Model Context Protocol, so an agent
can ask "which assets reference this actor" or "raise the attack of every
Bokoblin variant by ten percent" and get structured answers, not screen
scrapes.

The raw data is also hostile to quick inspection. Files sit under a dump root
whose shape depends on who dumped them; most are Yaz0-compressed, and the
compression is marked by an `s` pushed into the extension (`.sbyml`,
`.sbactorpack`), so a canonical name and an on-disk name disagree by one
character. Archives nest inside archives. The two common document formats, BYML
and AAMP, are binary trees whose text rendering is a dialect of YAML with type
tags. Every resource's size is duplicated in a resource size table that the game
consults before loading.

So `botw-mcp` puts all of that behind one interface: resolve names, read a
document as JSON or as an outline, search a dump, convert to YAML and back, and
write one value without repacking an archive by hand. Writes are the part worth
being careful about, so they go through explicit output paths, and a repack is
thrown away unless every member except the changed one comes back byte-identical.

## Requirements

### Running

- The `botw-mcp` binary, from
  [GitHub Releases](https://github.com/NiceneNerd/botw-mcp/releases) or built
  from source (below). A release binary needs nothing else from this list.
- An MCP client, such as [OpenCode](https://opencode.ai).
- Recommended when the client is an agent: the `botw-modding` skill in
  `.opencode/skills/`, which says where BOTW keeps things.
- Optional: a Breath of the Wild dump, Switch or Wii U, unpacked (not a `.wua`
  or `.xci`). Any of the usual layouts works: the dump root, a `content/`
  folder, a `romfs/` folder, or a full `atmosphere/contents/<title id>/romfs`
  tree. A dump is only needed to resolve canonical resource paths
  (`Actor/Pack/Foo.bactorpack`) across base/update/DLC and to report which
  layer supplies a file. Every tool also takes plain filesystem paths, so
  inspecting, converting and editing BOTW files needs no dump at all.

### Building

- **Rust 1.100** or newer. The crate is edition 2024 and the pinned `rmcp` sets
  that MSRV.
- A **C toolchain**, because `rustc-hash` and the Yaz0 code compile a little C.
  On Debian/Ubuntu: `sudo apt install build-essential`.
- **`git` with network access**, because two dependencies (`msyt`, `msbt`) are
  pinned to git tags.

## Install

From a release:

```sh
# grab botw-mcp-<platform>.tar.gz (or .zip on Windows) from GitHub Releases
tar -xzf botw-mcp-linux-x86_64.tar.gz
sudo install -m755 botw-mcp /usr/local/bin/botw-mcp   # or ~/.local/bin
```

From source:

```sh
cargo build --release --locked
sudo install -m755 target/release/botw-mcp /usr/local/bin/botw-mcp
```

If `CARGO_TARGET_DIR` is set, the binary lands under it instead of `target/`.
The first build spends most of its time on `roead` and `rmcp`; later builds are
quick.

Register the server with OpenCode in `~/.config/opencode/opencode.jsonc`. The dump flags
are repeatable, and lookup order is update, then DLC, then base, matching the
game:

```jsonc
{
  "mcp": {
    "servers": {
      "botw-mcp": {
        "type": "local",
        "command": [
          "/usr/local/bin/botw-mcp",
          "--base", "/mnt/dumps/botw/content",
          "--update", "/mnt/dumps/botw-update/content",
          "--dlc", "/mnt/dumps/botw-dlc/content"
        ]
      }
    }
  }
}
```

All three dump flags are optional. With none of them, pass real file paths to
the tools; `find` still lists stock resource names, it just cannot say where
they live on disk.

Other flags:

- `--platform switch|wiiu` picks the stock table that `find`, `is_stock` and
  `info` consult (default `switch`). Set it when the dump is a Wii U copy.
- `--read-only` refuses every write; useful when you only want to look.
- `--max-items` (default `100`) caps the default row count of list tools.
- `--max-value-bytes` (default `4096`) caps inline binary previews.

## Usage

### Addressing files

A tool takes either a filesystem path or a **canonical resource path**: the path
under `content/` with the Yaz0 `s` removed, such as
`Actor/Pack/Enemy_Bokoblin_Senior.bactorpack` or
`Map/MainField/A-1/A-1_Dynamic.mubin`. DLC resources keep their `Aoc/0010/`
prefix. Canonical paths are resolved through the configured dump roots; with no
dump configured, use filesystem paths.

Use `//` to step into an archive, as deep as the nesting goes:

```text
Pack/TitleBG.pack//Actor/Pack/Foo.sbactorpack//Actor/ActorLink/Foo.bxml
```

Inside a document, a query is a `/`-separated path. `*` matches every child and
`[n]` picks one array element. BYML hash keys are written in decimal or with a
`0x` prefix. AAMP queries skip the wrapper levels, so a parameter is addressed
the way it is written in the outline: `/DirectionalLight/DirectionalLight0/Direction`.

### Tools

Read:

- `info` — format, endianness, BYML version, sizes, compression layers, and
  whether the file matches the stock game.
- `find` — search the stock resource list for canonical paths and say which dump
  layer supplies each one.
- `is_stock` — vanilla, modified, or new, by comparing against the stock hashes.
- `sarc_list` — archive members with stored sizes and per-member compression.
- `doc_outline`, `doc_get`, `doc_search`, `doc_table` — structure, values, text
  search, and table rendering for BYML and AAMP.
- `aamp_names` — turn CRC32 parameter hashes back into names.
- `msyt_list`, `msyt_get` — messages in `.msbt` archives.
- `rstb_get` — one resource size table entry, by name or hash.

Write:

- `convert` — binary to YAML (or MSYT YAML, or RSTB JSON) and back, preserving
  endianness and optionally compression.
- `extract` — unpack an archive, with optional Yaz0 decompression.
- `doc_set`, `doc_remove` — one value at a time, as roead YAML text.
- `sarc_write` — replace or add one member; the rest of the archive is verified.
- `msyt_set` — replace one message, with plain text or its control-code
  structure.
- `rstb_set` — record a size estimate; the table may only grow.

Writes never touch the configured dump. The first write of a file needs an
`output` path, and after that the session may rewrite the file it created. A
nested write rebuilds the archive chain from the inside out, keeps any archive
prefix, keeps each member's compression, and verifies the members it did not
change.

Typical loop, on a value you want to see before you commit it:

```text
info(path="Actor/Pack/Enemy_Bokoblin_Senior.bactorpack")
doc_outline(path="Actor/Pack/Enemy_Bokoblin_Senior.bactorpack//Actor/ActorLink/Enemy_Bokoblin_Senior.bxml")
doc_get(path="…//Actor/ActorLink/Enemy_Bokoblin_Senior.bxml", query="/LinkTarget/ActorScale")
doc_set(path="…//Actor/ActorLink/Enemy_Bokoblin_Senior.bxml", target="/LinkTarget/ActorScale", value="1.5", output="/mods/Actor/Pack/Enemy_Bokoblin_Senior.bactorpack")
```

For anything wider than one value, convert to YAML, edit with ordinary file
tools, convert back, then put the result into its archive:

```sh
# the tools write the files; this is the shape of the round trip
convert(path="Actor/GeneralParamList/Enemy_Bokoblin.bgparamlist", to="yaml", output="/tmp/params.yml")
convert(path="/tmp/params.yml", to="binary", output="/tmp/params.bgparamlist", format="aamp")
sarc_write(path="Actor/Pack/Enemy_Bokoblin.sbactorpack", member="Actor/GeneralParamList/Enemy_Bokoblin.bgparamlist", data_path="/tmp/params.bgparamlist", output="/mods/Actor/Pack/Enemy_Bokoblin.sbactorpack")
```

## Releases

Push a tag like `v0.2.0` and `.github/workflows/release.yml` builds the server
for Linux (x86_64), Windows (x86_64) and macOS (Apple Silicon and Intel), then
attaches the archives and SHA-256 checksums to the GitHub release for that tag.
Running a downloaded binary needs none of the build requirements above.

## Contributing

Issues and patches are welcome at
<https://github.com/NiceneNerd/botw-mcp/issues>. Please include the file you were
working with, or at least its canonical path and a short `info` dump, because
most bugs in this domain are format-specific.

## License

This software is licensed under the terms of the GNU General Public License,
version 3 or later.

## Special Thanks

Most of the heavy lifting is done by my own crates, reused here unmodified:
[`roead`](https://github.com/NiceneNerd/roead) for BYML, AAMP, SARC and Yaz0,
[`msyt`](https://github.com/NiceneNerd/msyt) for MSBT,
[`rstb`](https://github.com/NiceneNerd/rstb-rust) for the resource size table,
and [`botw-utils`](https://github.com/NiceneNerd/botw-utils-rust) for the stock
hashes and extension lists.

Beyond those, thanks to [`rmcp`](https://github.com/modelcontextprotocol/rust-sdk)
for the MCP framework, to [ZeldaMods](https://zeldamods.org/) for documenting
the formats in the first place, and to [UKMM](https://github.com/NiceneNerd/UKMM)
and [Hyrule-Builder](https://github.com/NiceneNerd/Hyrule-Builder) for showing
what the game accepts.
