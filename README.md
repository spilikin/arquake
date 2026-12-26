# ARQuake: Arcus Quake

**The 1996 original, rebuilt in Rust. Celebrating 30 years of Quake.**

A modern port of the Quake engine. macOS and Apple Silicon first.

Player movement is the original QuakeWorld physics, air steering and bunny
hopping included. It is tested to match the original C code bit for bit.

**Status:** single player, cooperative play and deathmatch work, driven by the
original QuakeC game code, with sound, effects, menus and saved games. Friends
can join over the internet with an invitation link.

## Install

You need a Mac with Apple Silicon and macOS 14.2 or later, and the data files of
a Quake copy you own.

With [Homebrew](https://brew.sh):

```sh
brew install --cask spilikin/tap/arquake
```

Without it, download the zip file of the
[latest release](https://github.com/spilikin/arquake/releases/latest), unpack it
and move the app to Applications. It is signed and notarized.

When you open it for the first time, it asks for your Quake copy. Choose the
folder that contains `id1` with the file `pak0.pak`, or [one small game
file](#one-small-file). The original and the 2021 rerelease both work. The app
keeps a copy of what it needs in `~/Library/Application Support/arquake`.

To choose another copy, to remove it from the app or to reset the options, press
Command and comma and open the last item, "Game data, reset".

The app looks for a new version on GitHub when it starts and installs it when you
say so: "Updates" in the options. There you can also ask for beta versions or turn
the check off. Homebrew notices such updates, so you can use both.

To update or remove it with Homebrew:

```sh
brew upgrade --cask arquake
brew uninstall --cask arquake          # keeps settings and saved games
brew uninstall --cask --zap arquake    # removes them, too
```

Homebrew also installs the command `arquake`, which takes the options below.

## Build from source

You need Rust. Put the pak files here:

```
gamedata/id1/              original
gamedata/rerelease/id1/    2021 rerelease, used if present
gamedata/rerelease/mg3/    its expansion Dawn of the Machine, optional
```

Music is played if a `music` directory lies next to the pak files, with
`track02.ogg` or `track02.mp3` and so on.

Then:

```sh
cargo run --release                             # starts with the menu
cargo run --release -- --map e1m1 --skill 2     # starts a level
cargo run --release -- --help
```

| Key | Action |
| --- | --- |
| WASD, mouse | move, look |
| Left mouse button | attack |
| 1 to 8, wheel | choose a weapon |
| 9 | laser cannon of the expansion |
| Space | jump, swim up |
| C | sink in water |
| Shift | walk |
| Tab | scores |
| T | chat |
| I | copy an invitation, when hosting |
| F6, F9 | quick save, quick load |
| F | fly through walls (single player) |
| R | restart the level (single player) |
| V | speed display |
| F11 | fullscreen |
| Esc | menu |

Shadows, relief and highlights on models are new. Switch "Modern light" off in
the options to get the look of the original.

A crosshair can be switched on in the options, too. The original had none.

All keys except F11 and Esc can be changed in the menu. Settings and saved
games are kept in `~/Library/Application Support/arquake`.

## Expansion

The expansion *Dawn of the Machine* needs the rerelease of Quake. If the folder
that you choose contains both, the app takes both. Otherwise add it later: open
"Game data, reset" in the options, then "Add an expansion", and choose its folder
`mg3` or a packed file. It can be removed there without touching Quake.

"New game" and the page for hosting then ask which campaign to play. Everybody
who joins needs the expansion, too. On the command line, it is `--game mg3`.

Other expansions do not work yet.

## One small file

```sh
arquake --pack quake.arq
```

This writes everything that the game needs into one file: about 70 MB instead of
300 MB for the rerelease with its music. Add `--original` for the original
edition. Maps, models and pictures stay exactly the same. Music and the sounds of
the rerelease are compressed with Opus.

The expansion goes into a file of its own, about 135 MB instead of 570 MB. Keep
the name `quake-mg3.arq` and put it beside `quake.arq`:

```sh
arquake --game mg3 --pack quake-mg3.arq
```

The rerelease has more detailed monsters, weapons and items, which show
automatically. Files that were packed with version 0.4 or older still work, but
lack them. Pack again to get them.

To play it, double-click it or choose it in the app, or use `--basedir quake.arq`.
An expansion beside it comes along. The file contains copyrighted game data, so keep it to yourself.

## Play together

One player hosts, in the menu under Multiplayer or with `--host`, and presses I
to copy an invitation. The others open the link and click on the button there, or
paste it in the menu under Multiplayer. Nobody needs an account or has to change the router. Everybody
needs the same map files.

```sh
arquake --host                            # cooperative
arquake --host --deathmatch --map dm4
arquake --host --local                    # not on the internet
arquake --dedicated --map start           # server only, prints an invitation
arquake --join LINK                       # or an address in the local network
```

The invitation of a computer stays the same until its owner replaces it in the
menu. Guests can be removed there, too.

Connections use [iroh](https://www.iroh.computer). They are encrypted and go
directly from player to player if the networks allow it. The game says so when
somebody joins and when it changes: "Connected directly, 23 ms" or "Connected
through a relay, 80 ms". The scores (Tab) show it for every player. Players can
then see each other's IP address. Otherwise a relay server passes on the
packets, which it cannot read. The public relays are free but limited, which is
enough for about four guests. `--relay URL`, or `relay URL` in `settings.txt`,
uses another one.

In the local network, `--join ADDRESS` works without the internet, over UDP port
27500. That connection is not encrypted.

## Test

```sh
cargo test --workspace
cargo test --workspace -- --include-ignored   # needs the game data
```

The comparison with the original needs its source:

```sh
git clone https://github.com/id-Software/Quake.git
```

## License

GPL-2.0-or-later. Derived from the Quake source code, Copyright (C) 1996-1997
Id Software, Inc. The game data is not included.

---

Made with [Claude](https://claude.com/claude-code), Christmas 2026 🎄
