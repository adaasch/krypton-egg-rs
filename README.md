<p align="center">
  <img src="banner.png" alt="Krypton Egg — Unofficial Rust Port banner" width="100%" />
</p>

# Krypton Egg — native Rust port

An unofficial cross-platform reimplementation of **Krypton Egg** (C2V, 1994),
the DOS breakout game with spells, enemies, hordes and boss battles.

This repository contains only source code. It does not include the original
game binary, artwork, audio, levels, `KE.EXE`, or `KE.RSC` (the original INFO
page text is retained in source; see `NOTICE`). You must supply `KE.RSC` from
a legally obtained copy of the original game.

> Fan project, not affiliated with or endorsed by C2V or the original authors.
> Krypton Egg and all original content remain the property of their respective
> copyright holders.

## Requirements

- Linux, Windows 10+, or macOS
- Rust and Cargo
- A C compiler (Linux: gcc/clang plus X11/Wayland dev headers; Windows: MSVC
  Build Tools; macOS: Xcode Command Line Tools)
- Your own `KE.RSC` file from a legal copy of Krypton Egg

The bundled `miniaudio` backend needs no external SDL or audio runtime. If no
audio device is available, the game runs silently.

## Build

```sh
cargo build --release
```

## Run

```sh
./target/release/krypton-egg-rs --rsc /path/to/KE.RSC
```

`KE.RSC` can also come from `KE_RSC`, a positional argument, the current
directory, the executable directory, or the platform user data directory.

Options:
- `--data-dir <DIR>` — highscore directory (also `KE_DATA_DIR`)
- `-h, --help`, `-V, --version`

Highscores are saved to `<data-dir>/highscores.lst` in the platform user data
directory by default. Missing or invalid `KE.RSC` gives an error and exits.

All original palettes, screens, sprites, levels, music and SFX are decoded
directly from `KE.RSC` at runtime.

## Controls

| Menu | |
|---|---|
| `P` / click **PLAY** | Start game |
| `S` / click **SCORES** | Hall of Fame |
| `I` / click **INFO** | Original info pages |
| `O` / click **SETUP** | Options: music/SFX volume & mute, start level, start lives |
| `Space` | Checkpoint / cheat code entry |
| `F` | Toggle fullscreen |
| `Esc` / `X` | Quit |

| In game | |
|---|---|
| Mouse / arrow keys | Move racket |
| Left mouse / `Space` | Release glued ball |
| Right mouse click / `Ctrl` press | Fire weapon |
| `P` / `Space` | Pause |
| `S` | Mute |
| `Esc` | Kill racket (lose a life) |

The SETUP menu adjusts music/SFX volume (10% steps), music/SFX mute,
start level (1-60) and start lives (1-10). Up/Down select a row, Left/Right
(or held arrows) adjust it, Space/Enter toggles/adjusts, and the on-screen
minus/plus and ON/OFF boxes can be clicked. Settings are saved to
`options.lst` in the same data directory as `highscores.lst`.

`Space` also advances info/ending pages and confirms high-score name entry.
Valid checkpoint codes restore both level and lives; original menu codes
`DADA`, `D0D0` and `0000` work.

## Features

- All 60 levels, 28 spells, enemies, hordes and six boss battles
- Original animation scripts, brick/spell/enemy logic and checkpoint codes
- Resizable 4:3 aspect-preserving window with nearest-neighbour scaling
- In-memory `KE.RSC` decoding; no extracted asset directory needed
- DIG music loops and 45 SFX mixed through bundled `miniaudio`
- Pointer capture on Linux/X11 and Windows; cursor hidden on macOS

## License

The Rust source code is licensed under **GPL-3.0-or-later**; see `LICENSE`.
This does not cover Krypton Egg, its artwork, audio, levels, text or name, or
a user-supplied `KE.RSC`. See `NOTICE`.
