# Contributing to Wu

Thank you for helping with Wu. Every pull request must follow these rules. If a pull request does not follow them, we will ask you to fix it or we will close it.

## No spam

- Only open a pull request that you built, ran and tested yourself.
- Do not open many small pull requests that change wording, whitespace or style without a real reason.
- Do not open pull requests that only bump dependencies, unless a maintainer asks for it.
- Do not repost a closed pull request without changes. Reply on the original one instead.

## AI tools

You can use AI tools to help you write code. You are still the author, and you are responsible for every line.

- Read and understand the whole diff before you open the pull request.
- Do not add an AI agent as the author or co-author of a commit. Remove `Co-Authored-By:` lines that name an agent, for example Claude, Codex, Copilot, Cursor or Gemini.
- Do not add "Generated with" lines or similar tool credits to commit messages or pull request descriptions.
- Do not paste long AI-written text into issues, pull requests or comments. Write short and plain.

## Code

- Follow the Rust guidelines in [AGENTS.md](AGENTS.md).
- Comments must be rare. If a reader can misread the code without a comment, write one. Examples are a hidden constraint or a workaround for an outside tool. Keep it to one short line.
- Do not write comments that explain what the code does, describe a design, or tell the story of a fix.
- Do not use `unwrap()` or other calls that can panic. Do not silently ignore errors.
- Do not reformat files you did not change. Do not run `cargo fmt` on the whole workspace. Use `rustfmt` on the files you changed.
- Put user-facing text in `t!()`, `n!()` or `tc!()`, and add the Simplified Chinese text to `assets/locales/zh-CN`. A new action also needs an entry in `assets/locales/zh-CN/actions/`.

## Tests

- If you fix a bug or add a behavior, add a test for it where possible.
- Run the tests and clippy for the crates you changed:

  ```sh
  cargo test -p <crate>
  ./script/clippy -p <crate>
  ```

- In the pull request, say which platforms you tested on.

## Commits

- Write a short commit title in the imperative mood, with a capital letter and no period, for example `Fix crash in project panel`.
- Do not use prefixes like `fix:` or `feat:`.
- Use your own name and email as the author.

## Pull requests

- Fill in the pull request template.
- For a user-facing change, add one line under `## Unreleased` in [.github/release/CHANGELOG.md](.github/release/CHANGELOG.md).
- End the description with a `Release Notes:` section, as the template shows.
- For a visual change, add a screenshot or a short video.
