# dreambot

A Telegram bot for Jungian inner work: journal entries, guided dream analysis and active imagination, filed into a markdown/git notes repo by Claude Code, with symbols linked into an Obsidian graph.

Write anything to the bot and it lands in `inbox/`. `claude -p` files it into `journal/`, `dreams/` or `imagination/`, adds frontmatter and `[[wikilinks]]`, and maintains one file per recurring symbol in `symbols/`. Nothing Claude does is kept until you approve it with `/ok`.

## Commands

| | |
|---|---|
| any text | first line is the title; `dream:` / `journal:` / `imagination:` prefix picks the folder |
| `/journal` | asks for a title, then the entry |
| `/sleep` | 7-step dream analysis (record, key images, associations, amplification, compensation, both levels, what it wants); Claude offers mythological parallels at step 4 |
| `/get` | pick a category, then an entry; `/get dreams <part of name>` to search |
| `/ask <q>` | ask Claude about your notes (read-only) |
| `/diff` `/ok` `/undo` | review, commit or revert Claude's filing |
| `/skip` `/done` | inside a guided session |

Every Claude reply ends with the model, tokens and list-price cost of that call.

## Setup

Needs Rust, git and an authenticated [Claude Code](https://claude.com/claude-code) CLI.

```sh
git clone <this repo> ~/dreambot && cd ~/dreambot && cargo build --release

# notes repo
mkdir -p ~/notes/{inbox,journal,dreams,imagination,symbols} && cd ~/notes && git init
ln -s ~/dreambot/notes-template/CLAUDE.md ~/notes/CLAUDE.md

# bot token from @BotFather; chat id from https://api.telegram.org/bot<TOKEN>/getUpdates after messaging the bot
printf 'TG_TOKEN=...\nTG_CHAT=...\n' > ~/.config/dreambot.env && chmod 600 ~/.config/dreambot.env

ln -s ~/dreambot/dreambot.service ~/.config/systemd/user/dreambot.service
systemctl --user enable --now dreambot
```

Paths assume `~/dreambot` and `~/notes`; edit `dreambot.service` otherwise. Only the chat id in `TG_CHAT` is served.

Open `~/notes` as an Obsidian vault and press `Ctrl+G` for the graph.

`notes-template/CLAUDE.md` is the rulebook Claude follows when filing and answering. Edit it to change how entries are tagged and linked.
