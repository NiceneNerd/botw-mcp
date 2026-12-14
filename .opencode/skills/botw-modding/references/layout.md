# Dump inventory

Counts come from the Switch stock hash table bundled with `botw-utils`
(121,826 canonical resource names). Pack members are counted separately, as
`<pack>/<member>`, so `Pack/` looks small for how much it holds.

## Top level

| folder | entries |
| --- | ---: |
| `Actor/` | 35,357 |
| `Aoc/` | 14,851 |
| `Terrain/` | 8,368 |
| `Voice/` | 7,562 |
| `Model/` | 6,467 |
| `UI/` | 4,393 |
| `Physics/` | 2,703 |
| `Sound/` | 1,826 |
| `NavMesh/` | 1,404 |
| `Camera/` | 1,349 |
| `anim/` | 1,323 |
| `Map/` | 1,199 |
| `EventFlow/` | 1,110 |
| `Event/` | 999 |
| `Effect/` | 981 |
| `Pack/` | 974 |
| `Game/` | 699 |
| `blyt/` | 339 |

The lowercase folders (`anim/`, `blyt/`, `timg/`, …) are UI layout resources
and their animations; they belong to the menus, not the world.

## Actor

| folder | entries |
| --- | ---: |
| `Actor/Pack` | 7,491 |
| `Actor/ActorLink` | 7,491 |
| `Actor/ModelList` | 5,590 |
| `Actor/AS` | 4,858 |
| `Actor/Physics` | 3,673 |
| `Actor/GeneralParamList` | 1,631 |
| `Actor/AIProgram` | 737 |
| `Actor/AnimationInfo` | 625 |
| `Actor/AISchedule` | 599 |
| `Actor/UMii` | 442 |
| `Actor/ASList` | 435 |
| `Actor/Recipe` | 316 |
| `Actor/DropTable` | 253 |
| `Actor/Chemical` | 185 |

`Actor/Pack` and `Actor/ActorLink` have exactly one entry each per actor, and
the stem matches: `Actor/Pack/Foo.bactorpack` belongs to
`Actor/ActorLink/Foo.bxml`. The other folders are optional per-actor user files,
named by the corresponding `…User` field in the ActorLink.

## Map

| folder | entries |
| --- | ---: |
| `Map/MainField` | 566 |
| `Map/CDungeon` | 481 |
| `Map/DungeonData` | 120 |
| `Map/MainFieldDungeon` | 25 |
| `Map/SetData` | 7 |

A cell such as `Map/MainField/A-1/` holds:

| file | purpose |
| --- | --- |
| `A-1_Dynamic.mubin` | placed objects: enemies, items, props, rails |
| `A-1_Static.mubin` | static placement, tied to terrain |
| `A-1_TeraTree.blwp` | terrain tree/LOD layout |
| `A-1.NN_Clustering.blwp` | clustering for streaming (`00`, `01`, `10`, `11`) |
| `A-1_Clustering.blwp` | Wii U-era or Aoc variants |

`Map/DungeonData/CDungeon/<name>.bdgnenv` holds per-dungeon AAMP settings.

## Common extensions

| extension | count | format |
| --- | ---: | --- |
| `.mate` | 9,659 | terrain material |
| `.hght` | 9,659 | terrain heightmap |
| `.stera` | 9,174 | terrain archive (opaque) |
| `.bfstm` | 9,103 | audio stream |
| `.agstats` | 8,960 | static actor placement (map data) |
| `.extm` | 7,760 | terrain extension map |
| `.bactorpack` | 7,686 | actor SARC |
| `.bxml` | 7,630 | AAMP (ActorLink and friends) |
| `.bfres` | 6,685 | model and texture |
| `.bmodellist` | 5,715 | BYML model list |
| `.bas` | 5,289 | animation sequence (AAMP) |
| `.bphysics` | 3,772 | rigid body (AAMP) |
| `.hknm2` | 2,706 | Havok navmesh |
| `.hktmrb` | 2,560 | Havok terrain |
| `.bmaptex` | 2,344 | map texture |
| `.bars` | 2,298 | audio resource set |
| `.blwp` | 1,655 | terrain clustering (BYML) |
| `.bgparamlist` | 1,636 | gameplay parameters (AAMP) |
| `.bitemico` | 1,559 | item icon |
| `.bcamanim` | 1,355 | camera animation |

The formats this server understands: `.byml`-family BYML (`byml`, `bgdata`,
`blwp`, `bmodellist`, `mubin`, `bassetting`, …), AAMP (`bxml`, `bas`,
`bgparamlist`, `bphysics`, `bdgnenv`, …), SARC (`pack`, `bactorpack`,
`sarc`, `beventpack`, `blarc`, `stera`, …), MSBT (`msbt`), and RSTB
(`rsizetable`). Everything else is reported as `binary` and passed through
untouched.

## Resource size table exclusions

Following Hyrule-Builder's `EXCLUDE_RSTB`, these do not get table entries:

```text
pack bgdata txt bgsvdata yml json ps1 bak bat ini png bfstm py sh old stera
```

`Actor/ActorInfo.product.byml` is the notable exception among documents: it has
no entry, because the engine reads it before the table is usable.

## Archives never to repack

```text
tera_resource.Cafe_Cafe_GX2.release.ssarc
tera_resource.Nin_NX_NVN.release.ssarc
*.baatarc
*.sgenvb
*.ssarc   (the above terrain archives)
*.sblarc
*.sfarc
```

These are read straight from the file system by the engine. A repack changes
offsets and alignment, and the game refuses to load the result. The server
reports them as opaque binaries; leave them that way.
