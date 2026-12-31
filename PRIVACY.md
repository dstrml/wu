# Privacy policy

Last updated: 31 December 2026

Wu doesn't collect any data about you. There is no account to create, no telemetry, no analytics and no crash reporting.

## Data on your computer

Wu saves your settings, recent projects, unsaved changes, agent chats, agent logins, extensions and logs on your own computer. None of it is ever sent to us.

They are kept in these folders until you delete them:

| System | Settings | Everything else |
| --- | --- | --- |
| macOS | `~/.config/wu` | `~/Library/Application Support/Wu` and `~/Library/Logs/Wu` |
| Linux | `~/.config/wu` | `~/.local/share/wu` |
| Windows | `%APPDATA%\Wu` | `%LOCALAPPDATA%\Wu` |

## Coding agents

Wu can run Claude Code, Codex, OpenCode and Antigravity. When you chat with an agent, your messages, your attachments and any code it reads are sent to the provider behind the AI model, such as Anthropic, OpenAI or Google. Their privacy policy covers what happens to that data.

Wu also uses your Claude Code and Codex logins to show how much of your plan you've used and to switch between accounts. Your Claude Code login is only ever sent to Anthropic, and your Codex login only to OpenAI.

If you don't want to use agents, you can turn them off in settings.

## When Wu goes online

Wu connects to:

- GitHub, to check for updates and download them
- Zed's servers, to find, install and update extensions
- GitHub or wherever your repository is hosted, to show the profile pictures of commit authors
- Hugging Face and GitHub, to download the speech model the first time you use dictation. Your voice never leaves your computer.
- the websites that provide language servers and other developer tools, to download them

As with any website you visit, these services can see your IP address. They can also see which version of Wu and which operating system you use.

Extensions are made by other people and may connect to other services.

## Changes and questions

If this policy changes, we'll update this page. If you have a question, [open an issue on GitHub](https://github.com/dstrml/wu/issues).
