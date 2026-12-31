# Wu privacy policy

Last updated: 31 December 2026

This policy covers the Wu desktop app. Wu is a free, open source code editor published by [dstrml](https://github.com/dstrml).

## Summary

- Wu has no user accounts, telemetry, analytics or crash reporting.
- The publisher of Wu runs no server that receives your data, and does not sell or share data about you.
- Your code, chats and settings are stored on your computer.
- If you use a coding agent, your prompts and code go to the provider of that agent. Wu does not control what the provider does with them.

## What Wu stores on your computer

- Settings and key bindings.
- Recent projects, open files, search history and window layout, so that Wu can restore them. This includes the text of unsaved files.
- Agent chats: your messages, the agent's replies, tool output and a copy of each image that you attach.
- Copies of your Claude Code and Codex logins, for switching accounts. See "Agent logins" below.
- Extensions, language servers and, if you use dictation, a speech model.
- Log files, which can contain file paths and error messages. Wu does not send them anywhere.

These files are in the following folders:

| System | Settings | Other data | Logs |
| --- | --- | --- | --- |
| macOS | `~/.config/wu` | `~/Library/Application Support/Wu` | `~/Library/Logs/Wu` |
| Linux | `~/.config/wu` | `~/.local/share/wu` | `~/.local/share/wu/logs` |
| Windows | `%APPDATA%\Wu` | `%LOCALAPPDATA%\Wu` | `%LOCALAPPDATA%\Wu\logs` |

## Coding agents

Wu can run Claude Code, Codex, OpenCode and Antigravity. These are separate programs that you install and sign in to yourself. Wu starts an agent on your computer and passes your messages to it.

The agent can send the following to its provider:

- your messages, attached files and images
- code and other files from your project that the agent reads
- the output of commands that the agent runs
- your code changes, if you ask Wu to write a commit message

| Agent | Provider | Privacy policy |
| --- | --- | --- |
| Claude Code | Anthropic | <https://www.anthropic.com/legal/privacy> |
| Codex | OpenAI | <https://openai.com/policies/privacy-policy/> |
| Antigravity | Google | <https://policies.google.com/privacy> |
| OpenCode | The model provider that you choose in OpenCode | See that provider's policy |

If you set up an agent to use a different provider, your data goes to that provider instead.

Wu sends no messages or code to an agent until you use it. When you open a chat, Wu can also run the agent's own command to update itself. The permission setting of a chat controls what the agent can do without asking you.

## Agent logins

Wu never asks for your password. When you use Claude Code or Codex in Wu, it reads the login that the agent already saved on your computer. Wu uses this login to:

- show how much of your plan you used. Wu sends the login only to Anthropic (for Claude Code) or OpenAI (for Codex).
- switch between accounts. Wu keeps a copy of each login that you used, with the account's email address, name, organization and plan.

The copies are in the `agent-accounts` folder inside the data folder. They are not encrypted. On macOS and Linux, only your user account can read these files. On Windows, they have the normal protection of your user folder.

Wu does not read or copy OpenCode or Antigravity logins for account switching.

## Other connections

Wu connects to the following services. Each one can see your IP address, the Wu version and your operating system type.

| Service | When | What Wu sends |
| --- | --- | --- |
| GitHub | To check for Wu updates and download them, and to download some tools | The request only |
| Zed (`api.zed.dev`) | To list, install and update extensions | Your search text and the names of installed extensions |
| Git hosts, such as GitHub | To show pictures of commit authors | The repository name and commit ID. If you set `GITHUB_TOKEN` or `CODEBERG_TOKEN`, Wu also sends that token to GitHub or Codeberg |
| Hugging Face and GitHub | To download the speech model when you first use dictation | The request only |

Dictation runs on your computer. Wu does not send your voice anywhere.

Some features connect to other places because of what you open or set up. Examples are Git remotes, SSH servers, dev containers, language server downloads and web images in a Markdown preview. Extensions, language servers and agents are separate programs, and their own privacy policies apply.

## Your choices

You can change these in the settings:

| Setting | Effect |
| --- | --- |
| `"agent_chat": { "enabled": false }` | Turns off all agent features |
| `"agent_chat": { "dictation": false }` | Turns off dictation |
| `"auto_update": false` | Stops automatic checks for Wu updates |
| `"extension_auto_update": false` | Stops automatic extension updates |
| `"session": { "restore_unsaved_buffers": false }` | Stops saving the text of unsaved files |

## Keeping and deleting data

Wu keeps local data until you delete it.

- If you delete a chat, Wu deletes its messages. Copies of attached images stay in `agent_sessions/uploads` inside the data folder until you delete them there.
- The agent and its provider can keep their own copy of a chat. Delete it with their tools.
- To remove a saved login, delete its file in the `agent-accounts` folder. If the agent is still signed in to that account, Wu saves the login again the next time it checks your accounts.
- To delete everything, quit Wu and delete the folders listed above.

The publisher of Wu has no copy of your data, and therefore cannot look it up, export it or delete it for you.

## Security

Wu uses HTTPS for the services in the table above. Local data is not encrypted by Wu, so anyone who can use your computer account can read it. Use a strong password and disk encryption to protect it.

## Changes and contact

Changes to this policy are published in this file, and the [file history](https://github.com/dstrml/wu/commits/main/PRIVACY.md) shows each one.

If you have a question, open an [issue](https://github.com/dstrml/wu/issues). Issues are public, so do not include private information.
