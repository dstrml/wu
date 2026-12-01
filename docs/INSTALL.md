## Install

All releases are available [here](https://github.com/dstrml/wu/releases/latest).

### macOS (Apple Silicon and Intel)

#### Homebrew

```sh
brew install --cask dstrml/wu/wu
```

This installs Wu.app and adds the `wu` command. Wu is not signed with an Apple Developer certificate yet, so if macOS blocks the first launch, follow the quarantine steps below.

#### Manual install

1. Download the installer for your Mac, open it, and drag Wu into your Applications folder.
    - [**Apple Silicon**](https://github.com/dstrml/wu/releases/latest/download/Wu-aarch64.dmg) (M1 and later)
    - [**Intel**](https://github.com/dstrml/wu/releases/latest/download/Wu-x86_64.dmg)

   Wu is not signed with an Apple Developer certificate yet, so macOS will block it the first time you open it.
2. Open Terminal and run:

   ```sh
   xattr -d com.apple.quarantine /Applications/Wu.app
   ```

> If you'd rather not use Terminal: open Wu once (you'll see a "Wu can't be opened" or "Apple could not verify" message), then go to **System Settings → Privacy & Security**, scroll down, and click **Open Anyway** next to Wu. Confirm with your password.

3. Open Wu normally.

#### Command line

To open files and folders from Terminal with `wu`, choose **Wu → Install CLI** from the menu bar. It adds `wu` to `/usr/local/bin` and may ask for your password.

If that fails, for example because your account isn't an admin, add it yourself without a password:

```sh
mkdir -p ~/.local/bin
ln -sf /Applications/Wu.app/Contents/MacOS/cli ~/.local/bin/wu
```

If `wu` still isn't found, add `~/.local/bin` to your `PATH` by adding this line to `~/.zshrc`, then open a new Terminal window:

```sh
export PATH="$HOME/.local/bin:$PATH"
```

### Linux (x86-64 and AArch64)

Run this in a terminal:

```sh
curl -fsSL https://wu.dstrml.org/install.sh | sh
```

It installs Wu into `~/.local`, adds the `wu` command, and adds Wu to your app menu with its icon. Run it again any time to reinstall. Wu keeps itself up to date after that.

#### Manual install

1. Download the tarball for your platform.
    - [**Linux x86-64**](https://github.com/dstrml/wu/releases/latest/download/wu-linux-x86_64.tar.gz)
    - [**Linux AArch64**](https://github.com/dstrml/wu/releases/latest/download/wu-linux-aarch64.tar.gz)

2. Unpack its contents into `~/.local`:

```sh
tar -xzf wu-linux-$(uname -m).tar.gz -C ~/.local
ln -sf ~/.local/wu.app/bin/wu ~/.local/bin/wu
```

Make sure `~/.local/bin` is on your `PATH`, then run `wu`. This doesn't add Wu to your app menu; the install command above does.

#### WSL2

On WSL2, Wu draws with the CPU by default because the WSL GPU driver isn't fully standards-compliant. To try the GPU instead, start Wu with:

```sh
WGPU_ALLOW_UNDERLYING_NONCOMPLIANT_ADAPTER=1 wu
```

### Windows (x86-64)

Download the [installer](https://github.com/dstrml/wu/releases/latest/download/Wu-x86_64.exe) and click to run. The installer isn't code-signed, so Windows SmartScreen may warn you. Click **More info**, then **Run anyway**.
