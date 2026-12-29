# Waja

Waja is an open-source agent for the Mac desktop and the terminal, written in Rust. You say what you want done. It reads and edits files, runs commands in a real shell and hands parts of the work to a team of agents, with the model you choose. The app speaks English and Thai.

[Download for Mac](https://github.com/waja-agent/waja/releases/latest) · [คู่มือภาษาไทย](docs/waja-harness.md) · [Documentation](#documentation) · [Contributors](#contributors)

![Agent Office in a chat: 21 agents at their desks, in the review room and on a break](docs/images/agent-office.jpg)

*Agent Office shows a team at work. The pictures on this page were taken in the Mac app 0.2.8, with a sample project and a simulated model.*

## What it does

### Chat that works in your folder

Give it a task and follow the plan, the commands and the files it changes. View the changed lines beside the chat, and undo the file edits of a turn with one click. Long chats are summarized before the model runs out of room.

![A finished answer with a table, and the changed lines of two files beside it](docs/images/chat.jpg)

### Teams of up to 32 agents

Start a message with `@team` or press **Create team**. A lead splits the work, the agents do their parts at the same time and each answer is reviewed before it counts. In a Git project every agent can work in its own copy. Watch them in Agent Office, on a time scale or as a workflow. [More about teams](docs/teams.md)

![Swarm Dashboard with the office, the time of every agent and the details of one](docs/images/dashboard.jpg)

### Rooms

A room is one folder and one board for up to eight agents. Call them with `@`, and let them ask each other. A room has its own instructions, memory and messages that are sent at a time you set.

![A room where Ann asked Ben to check a total, with the room settings beside it](docs/images/room.jpg)

### You decide what it may do

Four modes go from **Manual**, which asks before most steps, to **Full access**. In **Auto** Waja asks before it deletes, publishes or touches secrets. Your own rules, written as in Claude Code, hold in every mode. [More about permissions](docs/permissions.md)

![An agent of a team waits at the door because it wants to delete a folder](docs/images/approval.jpg)

### Marketplace

Connect apps such as Notion, Linear and GitHub, and set for each of their tools whether agents may use it, ask first or not see it. Add skills and agents from GitHub after you have seen every file.

![The Marketplace with apps for everyday work, data and code](docs/images/marketplace.jpg)

### And more

- **Any model**: your own LiteLLM proxy, more than 20 hosted providers, local servers such as Ollama and LM Studio, or your ChatGPT plan without an API key. [Providers](docs/providers.md)
- **Your own agents**: give each a role, a model, skills, apps and a memory. An agent can also work with the Claude Code that you have installed.
- **Voice**: dictate in English, Thai or both. Speech is recognized on your Mac.
- **Desktop control**: let it point, click and type in other apps, one confirmed step at a time.
- **Browser**: open pages beside the chat. Scripts can read any public `https` page.
- **Scheduled messages**: have a chat, an agent or a room start work at a set time.
- **Phone**: scan a QR code to send tasks from your phone over your own network.
- **MCP and scripts**: connect MCP servers, and let the agent write JavaScript that calls its tools.

## Install

You need a Mac with Apple silicon and macOS 15 or later.

1. Download the DMG and `SHA256SUMS` from [the latest release](https://github.com/waja-agent/waja/releases/latest).
2. Run `shasum -a 256 -c SHA256SUMS` in the download folder.
3. Open the image and drag Waja into Applications.

The app is ad hoc signed and not notarized by Apple, so macOS may stop it from opening. Later versions install from **About Waja → Check for Updates**.

At the first start choose a provider, a model and a working folder. Then type a task and press Enter.

## In the terminal

Build it with the Rust version in `rust-toolchain.toml`. It runs on macOS arm64 and on Linux.

```bash
cargo build --release -p waja-cli
target/release/waja provider litellm <url-of-your-proxy>
target/release/waja model <id>
target/release/waja
```

Set the key yourself as `LITELLM_API_KEY`, in the environment or in `~/.waja/.env`. The app and the terminal share `~/.waja`. **A terminal session does not ask before it runs a command.** [More about the terminal](docs/terminal.md)

## Before you trust it with your files

- Commands run as you. There is no sandbox, and rules see the text of a command, not what a program does.
- What a command prints is sent to the provider of your model.
- A project folder that you trust can change settings. Read its `.waja` folder first.

[What the model can reach](docs/permissions.md#what-the-model-can-reach) tells the details.

## Status

Waja is young. The app has run real tasks through LiteLLM and a ChatGPT plan. The `anthropic` and `gemini` providers and most hosted presets are tested offline only. Linux x86_64 has not passed all tests in one run. [What was tested and what is open](docs/development.md#status)

## Documentation

| Page | What it covers |
| --- | --- |
| [Mac app](docs/app.md) | Workspace, settings, desktop control, pairing and voice |
| [Teams](docs/teams.md) | `@team`, Agent Office, the dashboard, reviews and working copies |
| [Permissions](docs/permissions.md) | Modes, approvals and your own rules |
| [Providers](docs/providers.md) | Keys, local models, ChatGPT, Claude Code and quota |
| [Tools](docs/tools.md) | File tools, scripts, MCP, goals and prompts |
| [Terminal](docs/terminal.md) | Sessions, trust and known limits |
| [Protocol](docs/protocol.md) | Drive Waja from another program |
| [Development](docs/development.md) | Build, test, package and status |
| [คู่มือภาษาไทย](docs/waja-harness.md) | คำสั่ง เอเจนต์ ห้อง Marketplace และกฎสิทธิ์ |

## Contributors

### Core Developers

| [<img src="https://avatars.githubusercontent.com/u/11708283?s=128" width="64" height="64" alt="MCode-Team">](https://github.com/MCode-Team) | [<img src="https://avatars.githubusercontent.com/u/23166477?s=128" width="64" height="64" alt="bunjamat">](https://github.com/bunjamat) |
| :---: | :---: |
| [@MCode-Team](https://github.com/MCode-Team) | [@bunjamat](https://github.com/bunjamat) |

### Community Contributors

| [<img src="https://avatars.githubusercontent.com/u/60727227?s=128" width="64" height="64" alt="xPocKDenGx">](https://github.com/xPocKDenGx) |
| :---: |
| [@xPocKDenGx](https://github.com/xPocKDenGx) |

<!-- Add Founder, UI/UX Designers and Testers as members are credited. Use GitHub avatar IDs and profile links, and keep email addresses private. -->

[View commit contributors on GitHub](https://github.com/waja-agent/waja/graphs/contributors)

## Origin and licence

Waja is a port of a0lite, which is MIT licensed and copyright Agent Zero, s.r.o. Waja is its own product and is not Agent Zero. It is under the MIT licence; `LICENSE` keeps the copyright line of Agent Zero, s.r.o. The working copies of teams are ported from [Open Vetta](https://github.com/openvetta/open-vetta) and stay under Apache-2.0, see `licenses/open-vetta-Apache-2.0.txt`.
