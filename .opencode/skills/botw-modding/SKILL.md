---
name: BOTW Modding
description: Breath of the Wild dump layout, file formats and modding rules, and how to drive the botw-mcp tools (info, find, doc_*, sarc_*, convert, msyt_*, rstb_*) to inspect and edit them
---

# Breath of the Wild data

Companion to the `botw-mcp` MCP server. The server reads and writes the files;
this skill explains what they are, how they point at each other, and which
edits the game will accept.

## Canonical resource paths

A resource name is the path under `content/`, with no `romfs/`, no title ID,
and no extension change:

```
Actor/Pack/Enemy_Bokoblin_Senior.bactorpack  ← content/…/Enemy_Bokoblin_Senior.sbactorpack
Map/MainField/A-1/A-1_Dynamic.mubin
System/Resource/ResourceSizeTable.product.rsizetable
Aoc/0010/Map/AocField/J-2/J-2_Dynamic.mubin   ← DLC keeps its Aoc/0010 prefix
```

Every tool takes either one of these names or a real filesystem path. Lookup
order is update, then DLC, then base dump, so an edited update file shadows the
base one. `find` searches the stock list of these names; anything you invent
yourself will not be in it.

Dumps differ in shape. The server accepts the common ones: a root holding
`content/`, a `content/` or `romfs/` folder itself, or the full
`atmosphere/contents/<titleid>/romfs` tree. A DLC root that starts at `0010` or
at `Aoc/0010` works too.

## The `s` means Yaz0

BOTW marks Yaz0-compressed files by squeezing an `s` in front of the
extension:

| on disk | canonical / RSTB key |
| --- | --- |
| `.sbyml` | `.byml` |
| `.sbactorpack`, `.spack`, `.ssarc` | `.bactorpack`, `.pack`, `.sarc` |
| `.sbfres` | `.bfres` |
| `.smubin`, `.sbxml`, `.smsbt` | `.mubin`, `.bxml`, `.msbt` |

The canonical name never carries the `s`. Member names inside an archive often
carry it the same way — `Actor/Pack/DgnMrgPrt_Dungeon119.sbactorpack` is a
compressed member — but not reliably: a message archive stores
`StaticMsg/Dungeon.msbt` uncompressed. `sarc_list` reports compression per
member from the data itself, so trust it over the name.

Two consequences. First, compression is part of the file's identity: writing
plain bytes to an `s`-prefixed name makes the game try to decompress nonsense
and crash. Second, `.sarc`, `.stats`, `.stera` and `.sgenvb` already start with
`s` and are *not* compressed — the marker is a second `s` (`.ssarc`), or an
extra prefix in the name.

Compression varies by resource. Check rather than assume: `info` reports
`yaz0` for the file itself, and `sarc_list` reports it per member.

## Directory inventory

| path | holds |
| --- | --- |
| `Actor/Pack/*.bactorpack` | one SARC per actor: its ActorLink, ModelList, AS/ASList, AIProgram |
| `Actor/ActorLink/*.bxml` | AAMP: which user files the actor loads, plus tags |
| `Actor/ModelList/*.bmodellist` | BYML: model entries that point at `Model/*.bfres` |
| `Actor/GeneralParamList/*.bgparamlist` | AAMP: shared gameplay parameters per actor |
| `Actor/Physics`, `Chemical`, `DamageParam`, `Recipe`, `DropTable`, … | optional per-actor AAMP/BYML user files |
| `Actor/ActorInfo.product.byml` | actor → profile mapping used at boot |
| `Map/<region>/<cell>/<cell>_Dynamic.mubin` | BYML: placed objects with transforms and params |
| `Map/<region>/<cell>/<cell>_Static.mubin` | BYML: static placement |
| `Map/<region>/<cell>/<cell>.NN_Clustering.blwp` | BYML: terrain/lod clustering |
| `Pack/*.pack` | container SARCs; `Pack/TitleBG.pack` alone holds most of Hyrule |
| `Pack/Bootup_<lang>.pack`, `Message/Msg_<lang>.product.sarc` | all game text |
| `Model/*.bfres` | models and textures |
| `Terrain/…` | terrain `.stera`, `.mate`, `.hght`, `.water.*` |
| `Event/*.beventpack`, `EventFlow/*.bfevfl` | shrines, cutscenes, quest flow |
| `System/Resource/ResourceSizeTable.product.rsizetable` | resource size table |

`references/layout.md` has the full counts and extension list.

## One actor, end to end

```
Actor/ActorLink/Enemy_Bokoblin_Senior.bxml
  LinkTarget
    AIProgramUser: Enemy_Bokoblin
    ASUser:        Enemy_Bokoblin
    ModelUser:     Enemy_Bokoblin_Senior
    PhysicsUser:   Enemy_Bokoblin
    ProfileUser:   Enemy_Bokoblin      ← a profile inside the executable, not a file
    ActorNameJpn:  青いボコブリン
    ActorScale:    1.0
  Tags
    Tag0: DisableCreateLodModel
```

`ProfileUser` and friends pick *users*, and the user name maps to a file by
prefix and extension: `ModelUser: X` loads `Actor/ModelList/X.bmodellist`,
`ASUser: X` loads `Actor/ASList/X.baslist`, `PhysicsUser: X` loads
`Actor/Physics/X.bphysics`. That mapping is why renaming a user without adding
the file breaks an actor silently.

Most gameplay numbers live in `Actor/GeneralParamList/<actor>.bgparamlist`
(health, attack, drops), not in the ActorLink.

## Maps

`<cell>_Dynamic.mubin` is a BYML map with `Objs` (and `Rails`, `Area`, …):

```yaml
Objs:
  - UnitConfigName: Enemy_Bokoblin_Senior
    HashId: !u 0x0AF0D14
    Translate: [-4046.61, 300.58, -3327.34]
    Rotate: [0.0, 1.2, 0.0]
    SRTHash: -135675777
    '!Parameters': {DropTable: Normal, SharpWeaponJudgeType: 0}
```

`UnitConfigName` names the actor; `!Parameters` overrides that actor's
parameters for this one placement. `SRTHash` and `HashId` tie the object to
static geometry and saved state — copy them from a neighbouring object of the
same actor when cloning, and do not invent values.

## Text

All text is in `.msbt` files inside one message archive per language,
`Message/Msg_XXxx.product.sarc` (`USen`, `EUen`, `JPja`, …). That archive lives
inside `Pack/Bootup_XXxx.pack`, so the full address is three levels deep:

```
Pack/Bootup_USen.pack//Message/Msg_USen.product.ssarc//StaticMsg/Dungeon.msbt
```

The message archive holds one `.msbt` per sub-corpus: `StaticMsg`, `QuestMsg`,
`EventFlowMsg`, `LayoutMsg`, `DemoMsg`, and a few small ones.

Editing one language leaves the others alone; a mod that should read correctly
in more than one language needs the same label edited in each. Text archives
are large and are often Yaz0-compressed, so on disk they may be `.ssarc`. Edit
the message archive rather than the whole bootup pack when you can.

## Resource size table

`System/Resource/ResourceSizeTable.product.rsizetable` is a compressed map from
CRC32 of the canonical name to a size estimate. The game uses it to reserve
memory before loading.

- Keys have no `s` prefix, and no root prefix; `Aoc/0010/…` keys keep the `Aoc`.
- Values may grow but must not shrink: if your file is bigger than the recorded
  estimate, raise it; if smaller, leave it.
- Not every file belongs in it. Skip `.pack`, `.bgdata`, `.stera`, `.txt`, and
  non-resource data, following `EXCLUDE_RSTB` in Hyrule-Builder.
- Adding a new resource without a table entry usually means it never loads.
- Switch tables are little-endian, Wii U big-endian; the file itself stores no
  marker, so the layout decides. `info` reports the detected endianness.

## Stock hashes

`is_stock` (and the `stock` block in `info`) compares a top-level file against
the stock table: an entry per stock resource, keyed by CRC32 of the canonical
name and holding the content hash. The verdict is one of:

- `vanilla` — same name and same bytes as stock
- `modified` — stock name, different bytes
- `new` — name not in the table

Pack members are listed as `<pack>/<member>`, e.g.
`Pack/TitleBG/Actor/Pack/Obj_IceMakerBlock.bactorpack`, so nested files compare
too. Only Switch is exhaustive; the Wii U table is coarser. The server compares
against Switch unless it was started with `--platform wiiu`, and either call can
override it with the `platform` argument.

A stock dump keeps most actor files inside `Pack/TitleBG.pack`, so
`Actor/ActorLink/Foo.bxml` often resolves only as a member:
`Pack/TitleBG/Actor/Pack/Foo/Actor/ActorLink/Foo.bxml`. `find` reports which of
the two exists and in which layer.

## Recipes

**Find and read something**

```
find(pattern="Actor/Pack/Enemy_Bokoblin_Senior.bactorpack")
info(path="Actor/Pack/Enemy_Bokoblin_Senior.bactorpack")
sarc_list(path="Actor/Pack/Enemy_Bokoblin_Senior.bactorpack")
doc_outline(path="Actor/Pack/Enemy_Bokoblin_Senior.bactorpack//Actor/ActorLink/Enemy_Bokoblin_Senior.bxml")
doc_get(path="…//Actor/ActorLink/Enemy_Bokoblin_Senior.bxml", query="/LinkTarget/ActorScale")
```

`//` descends into an archive, and chains as deep as the nesting goes. Path
steps are `/`-separated: a key, `*` for every child, `[n]` for an index. AAMP
paths skip `param_root`, `objects` and `lists`, so a parameter is addressed the
way it reads in the outline.

**Change one value**

`doc_set` writes the whole document back, rebuilding any archive chain around
it and verifying that the other members survive byte-identical. Pass `output` on
the first write; after that the session may rewrite that file in place.

```
doc_set(path="…/Enemy_Bokoblin_Senior.bxml", target="/LinkTarget/ActorScale", value="1.5", output="/mods/Actor/Pack/Enemy_Bokoblin_Senior.bactorpack")
```

Values are roead YAML: `5`, `1.5`, `true`, `!u 0x10`, `!f32 2.0`, `!str64 Foo`,
`!vec3 [0, 1, 0]`, `!color [1, 0, 0, 1]`. A bare scalar is coerced to the
parameter's existing type, so `value="1.5"` on an `f32` field stays an `f32`.

**Bulk edits: YAML round trip**

```
convert(path="…/GeneralParamList/Enemy_Bokoblin.bgparamlist", to="yaml", output="/tmp/params.yml")
# edit /tmp/params.yml with ordinary file tools
convert(path="/tmp/params.yml", to="binary", output="/tmp/params.bgparamlist", format="aamp")
sarc_write(path="/mods/Actor/Pack/Enemy_Bokoblin.sbactorpack", member="Actor/GeneralParamList/Enemy_Bokoblin.bgparamlist", data_path="/tmp/params.bgparamlist", output="/mods/Actor/Pack/Enemy_Bokoblin.sbactorpack")
```

The YAML is the real dialect, so hand-editing a `!vec3` into a plain list
changes the field type. `convert` back with the same `format` and endianness the
source used; `info` tells you both.

**Replace a file inside an archive**

```
extract(path="/mods/Pack/TitleBG.pack", output_dir="/tmp/titlebg", inner="Actor/ActorLink/Foo.bxml", decompress=true)
convert(path="/tmp/titlebg/Actor/ActorLink/Foo.bxml", to="yaml", output="/tmp/foo.yml")
convert(path="/tmp/foo.yml", to="binary", output="/tmp/foo.bxml", format="aamp")
sarc_write(path="/mods/Pack/TitleBG.pack", member="Actor/ActorLink/Foo.bxml", data_path="/tmp/foo.bxml", output="/mods/Pack/TitleBG.pack")
```

`sarc_write` keeps the member's previous compression, or infers it from the
name for a new member; pass `compress` to force it. `Pack/TitleBG.pack` is
large, so this is slower than editing a standalone file.

**Edit text**

A message archive is a SARC full of `.msbt` files, so list the archive first and
then address one file with `//`:

```
sarc_list(path="Pack/Bootup_USen.pack//Message/Msg_USen.product.ssarc", inner="StaticMsg")
msyt_list(path="…Msg_USen.product.ssarc//StaticMsg/Dungeon.msbt", pattern="Dungeon000")
msyt_get(path="…//StaticMsg/Dungeon.msbt", label="Dungeon000")
msyt_set(path="…//StaticMsg/Dungeon.msbt", label="Dungeon000", text="Tah Muhl", output="/mods/Pack/Bootup_USen.pack")
```

The write target is the outer archive: the rebuilt message file is put back into
it, every other member is verified, and the archive keeps its Yaz0 state. Use
`contents` instead of `text` to keep control codes such as `{color}` when only
part of a line changes.

**Record sizes after a change**

```
rstb_set(path="System/Resource/ResourceSizeTable.product.rsizetable", name="Actor/Pack/Foo.bactorpack", data_path="/mods/Actor/Pack/Foo.bactorpack", output="/mods/System/Resource/ResourceSizeTable.product.srsizetable")
```

It raises values, never lowers them, and writes Yaz0-compressed as the game
expects. Resource names here never carry the `s`.

## Rules the game enforces

- **Endianness is per dump, not per file.** Switch is little, Wii U big. Never
  convert between them; a big-endian file in a Switch dump is a crash.
- **AAMP is always little-endian**, even on Wii U (Nintendo is weird that way).
  The reader and writer here handle little-endian parameter archives only,
  which therefore covers both consoles. BYML, SARC and MSBT handle either byte
  order.
- **BOTW BYMLs are version 2.** roead's writer handles 2–4; keep 2 unless you
  have a reason, and never "upgrade" a document to test something.
- **Compression must match the name.** See the `s` table above.
- **A SARC must keep its prefix.** Some archives start with a header or padding
  before the `SARC` magic; `sarc_write` and nested writes preserve it, but
  hand-rolled tools usually do not.
- **Leave opaque archives alone.** `tera_resource.*.ssarc`, `baatarc`,
  `sgenvb`, `sblarc`, `sfarc` are read directly from disk by the engine; a
  repack changes offsets and the game will not load them.
- **The dump is read-only.** All writes go to an explicit `output` outside the
  configured roots. Build a mod tree (`content/…`) and let a mod manager deploy
  it.
- **New files need a table entry**, and new names will not appear in `find`.
- **Do not rename an actor's user files.** `ModelUser`, `ASUser`, `PhysicsUser`,
  and the rest are looked up by name, and a missing target fails quietly.

## Where to read more

- <https://zeldamods.org/wiki/Help:Contents> — the reference wiki: formats,
  file lists, and the modding help pages.
- <https://zeldamods.org/wiki/Message_archives> — message archive layout.
- <https://gamebanana.com/tuts/games/5866> — practical tutorials, organised by
  what you want to change.
- <https://github.com/NiceneNerd/UKMM> and
  <https://github.com/NiceneNerd/Wild-Bits> — mod manager and file editor; their
  source settles arguments about edge cases.
