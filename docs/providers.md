# Providers and plans

[Back to the README](../README.md)

Waja keeps its settings and chats in `~/.waja`. Set `WAJA_HOME` to use another folder. Your own `config.json`, `.env`, `AGENTS.md`, `skills/`, `prompts/`, `plugins/`, `commands/` and `references/` are directly in it.

Earlier versions had these in `~/.waja/config/.waja/`. The first start of this version moves them and leaves a link there, so that an earlier version goes on with the same files. The files that were in use go on being used. If `~/.waja` had a file or folder of the same name, which no version read until now, it is laid aside in `~/.waja/config/.waja-before/`, and `waja` names it at each start in the terminal until you remove it. When you had made `~/.waja/config/.waja` a link to a folder elsewhere, nothing moves and that folder stays in use. The same holds when it is a repository (`.git`), which would otherwise take in the keys and chats in `~/.waja`.

## LiteLLM (the first choice)

Point Waja at your own LiteLLM proxy and pick a model:

```bash
waja provider litellm <url-of-your-proxy>
waja models
waja model <id>
```

`waja models` lists what the proxy offers. Give the key in one of two ways:

- the environment variable `LITELLM_API_KEY`, or
- a line `LITELLM_API_KEY=...` in the file `.env` of the Waja home (`~/.waja/.env`). A variable that is already set in the environment is not replaced by the file.

Set the key yourself, in your own terminal or editor. Do not put it on a command line, in a config file under version control, or in a chat.

## Other providers

`waja provider` shows the current provider. `waja provider <name>` selects one of the presets that ship with Waja. The key of a provider is read from `<NAME>_API_KEY` (upper case, every character that is not a letter, a digit or `_` becomes `_`).

- `anthropic` (`ANTHROPIC_API_KEY`) and `gemini` (`GEMINI_API_KEY`): written from the official documentation and tested offline against it. Not yet run against the live API.
- Chat-completions providers: `openrouter`, `venice`, `openai`, `groq`, `deepseek`, `mistral`, `xai`, `together`, `fireworks`, `cerebras`, `nvidia`, `huggingface`, `moonshot`, `alibaba`, `zai`, `minimax`, `deepinfra`, `sambanova`, `vercel`, `waja-zen`, `waja-go`. They ship as presets and have never been run against their live APIs.
- `chatgpt`: the models of your ChatGPT plan. It takes a sign-in in the browser instead of a key, see below.
- Local servers: `ollama`, `lmstudio`, `llamacpp`, `vllm`. Give the address with `waja provider <name> <url>`.
- `custom`: any chat-completions endpoint. Give the address with `waja provider custom <url>`.

## Your ChatGPT plan

Choose **ChatGPT** as the provider in the app, then press [**Sign in with ChatGPT**](../ui/shots/window-setup-sign-in-light.png) (ล็อกอินด้วย ChatGPT). Without the app:

```bash
waja account connect chatgpt      # prints the address to sign in at, and waits up to 15 minutes
waja provider chatgpt
waja models
```

Waja signs in under its own name through the sign-in that OpenAI offers to other programs. It does not read the files of the Codex CLI. What it uses counts against the limits of your plan. The tokens are kept in `model-auth/chatgpt.json` in the Waja home, readable by your user only, and go to OpenAI alone. **Sign out** (ออกจากระบบ) or `waja account disconnect chatgpt` deletes them. You can also withdraw the permission in the settings of ChatGPT.

OpenAI does not document that the list of models tells how much each can take in. Waja uses the number if it is there. If it is not, Waja counts on 32,768 tokens and sums up long chats early, so set `context_window` in the config to what your model takes.

## Agents that work with Claude Code

An agent of a team can do its work with the [Claude Code](https://code.claude.com/docs/en/overview) that you have installed and signed in to, on your Claude plan. This is off until you switch it on.

> The documents of Anthropic do not clearly say that another app may drive Claude Code like this. Read [the terms](https://code.claude.com/docs/en/legal-and-compliance) before you switch it on. What it uses counts against the limits of your plan.

1. Install it with `npm install -g @anthropic-ai/claude-code` and sign in with `claude auth login`. Waja does not sign in for you. Of its files it reads only the [permission rules](permissions.md#permission-rules) in the settings, unless you switch that off.
2. Switch on [**Let agents work with Claude Code**](../ui/shots/window-settings-plans-claude-off-light.png) (ให้เอเจนต์ทำงานด้วย Claude Code) in **Settings → Providers**, or run `waja claude on`. `waja claude off` takes it back.
3. In the form of an agent choose [**Works with**](../ui/shots/window-agent-claude-light.png) (ทำงานด้วย) → **Claude Code**. In `agent.json` that is `"runs": "claude"`.

A team leader then hands work to this agent as to any other, for instance with `@team sequential Ada`. A chat with the agent itself still uses the model of Waja.

- Waja starts the unmodified program `claude` without your settings, hooks and plugins, and with its tools for files, searches and commands only. An agent that may only read gets no tool that writes or runs commands. Skills and apps of Waja are not there. The `deny` and `ask` rules in your settings of Claude Code hold all the same, because Waja judges each call by them.
- Before Claude Code uses a tool it asks Waja, and Waja decides by the mode of the chat as for its own tools: the same questions, the same refusals. In a session in the terminal Waja asks nothing, and so nothing is asked there either. What your [permission rules](permissions.md#permission-rules) deny or ask about is refused.
- None of the keys in the environment go to it, `ANTHROPIC_API_KEY` included, so the work never turns to paid use of the API by that. Waja also looks at `claude auth status` first: when Claude Code is signed in to the API and not to a plan, it does no work.
- When Claude Code uses a tool that Waja was not asked about, Waja stops the work and tells the leader. That can happen where an organization manages the settings of Claude Code. The first such step has run by then.
- It hands no work on, and no other model steps in when it fails or when the limit of the plan is reached. The leader is told why.

## What is left of your plans

**Settings → Providers → Plans and quota** (แผนและโควต้า) shows [how much of each plan is left](../ui/shots/window-settings-plans-light.png) and when it is reset. The numbers are read when you open the page or press **Refresh** (อ่านใหม่), and the page says how old they are.

- **ChatGPT**: read through the [Codex CLI](https://github.com/openai/codex), because OpenAI offers other programs no way to ask. Install it and run `codex login` with the same account. The numbers are those of the account that the Codex CLI is signed in with, even if Waja is signed in with another one.
- **OpenCode Go**: read from OpenCode with the key of the provider `waja-go`.
- **OpenCode Zen**: OpenCode does not tell what is left.
- **Claude Code**: it tells [its limits](../ui/shots/window-settings-plans-claude-light.png) only while it works, so the numbers are those of the last work of an agent. They are kept in `claude-code-quota.json` in the Waja home.

`waja query quota` prints the same as JSON.
