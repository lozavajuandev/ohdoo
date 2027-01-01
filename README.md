# Ohdoo

<img src="app/icons/128x128.png" width="96" alt="">

A desktop client for [Odoo](https://www.odoo.com) with tabs and several accounts
side by side. Written in Rust, for macOS, Windows and Linux.

> **Independent project.** It is not affiliated with or endorsed by Odoo S.A.
> "Odoo" is a trademark of Odoo S.A.

**Status: technical prototype.** The only download is a
[preliminary version](https://github.com/lozavajuandev/ohdoo/releases) for Macs with
Apple Silicon, older than this code and not notarized by Apple: macOS may refuse to
open it the first time. macOS is the platform under development; the code also
builds for Windows and Linux, but nobody has used it there day to day.

## What it does today

- Opens pages of one or more Odoo servers in tabs of a single window.
- Keeps each account in its own browsing profile: sign in to one server as two
  people at the same time, and nothing is shared.
- Opens a new tab in your instance without asking when you have only one. With
  several, such as two people on one database or two databases, it asks which.
  The people button lists them, to add or remove one.
- Lets you change the name, the color and the order of your accounts. The color
  stays with its account when you remove another one.
- Shows two tabs side by side, of one account or of two: `Cmd+Shift+L`, or
  right-click a tab. They come back together when you go to either of them.
- Marks an account as production or test. Its pages then show a red or a blue line
  on the top edge, also while the tabs are hidden, so that you do not take one for
  the other.
- Shows the fields of a record with their technical names, and next to them those of
  the same record in another account, to see what changed between production and test:
  `Cmd+Shift+I`, or right-click its tab. A line of an order that changed is marked,
  and a click on it goes on into its own fields. It only reads.
- Connects your AI agent, such as Claude Code, Cursor or Codex, to the accounts you
  choose, so that you can ask it about your Odoo. See [AI agents](#ai-agents).
- Puts the tabs on top or on the left, and hides them until the mouse touches the
  edge of the window. Hidden, nothing of them stays in sight (on Linux, a thin
  edge). They slide in and out. On the left the page makes room for them, so
  they never cover it; on top, on macOS, they lie over it. Drag a tab to move
  it. Tabs that do not fit on top scroll sideways.
- Opens with the tabs you had, and loads each one when you look at it.
- Puts a tab to sleep after 15 minutes out of sight, to free its memory. Tabs with
  unsaved changes, a half-written message, a call or a point of sale stay awake,
  and so does one tab per account to receive messages, unless it has to free memory
  as said below.
- Does not wait that long, on macOS, for a page that takes 700 MB of memory or more:
  it goes to sleep after one minute out of sight, also when it is the last tab of
  its account. While such a page stays awake, its tab shows a red arrow that says
  how much it takes. A click on the arrow loads the page again, which frees what it
  had piled up. A page with unsaved work only reloads, so that it can save; then a
  second click frees it.
- Counts what all the pages take together too, on macOS. Over 700 MB, the tabs that
  you have not looked at for 5 minutes go to sleep until the rest fits: the most
  forgotten first, and the last one of each account at the end and only if it is
  large, because a page has to listen in its place. When macOS warns that the whole
  system runs short of memory, all of those go, and when it is critical so does
  every tab that has been out of sight for a minute. A tab with unsaved work stays
  awake, as always.
- Frees the pages in sight as well, on macOS, once nobody has seen the window for 5
  minutes: the app is hidden, the window is minimized, covered by others or on
  another desktop, or the screen is locked or asleep. A heavy one goes then, and so
  do the others when the pages take too much together or the system runs short of
  memory. They load again by themselves when you come back to the window.
- Keeps receiving the messages of an account whose tabs all sleep, because the last
  one had to free memory or you put it to sleep yourself: a page of Odoo that you
  never see listens in their place, and goes away when one of the tabs wakes.
- Lists the files you save and shows them in their folder.
- Turns Odoo's chat notifications into system notifications. A click on one goes
  to its tab, the icon shows how many messages are unread, and the list of accounts
  shows whose they are.
- Opens with your session on macOS, if you want: menu Ohdoo > Open at Login. Then it
  starts out of sight, with only its icon in the Dock, and your messages arrive from
  the first minute.
- Turns the developer mode of Odoo on and off with the bug button or
  `Cmd+Shift+D`. A double click on the button loads the assets too. Like in Odoo,
  it is for the whole account: its other tabs change when they load again.
- Keeps the pages you add to your favorites with `Cmd+D`: a list,
  a report or a record. They are on this computer, not in Odoo.
- Finds a tab, a favorite, an account or a closed tab as you type (`Cmd+Shift+K`).
- Finds a text in the page (`Cmd+F`) from a small box in its corner, also inside
  the fields of a form. It counts and marks every match, and `nomina` finds
  `Nómina`. Hidden tabs stay hidden.
- Goes back and forward through what you saw in a tab, with `Cmd+[` and `Cmd+]`
  (`Alt` and the arrows on Windows and Linux) or with two fingers on the trackpad
  of a Mac.
- Makes the pages larger or smaller (`Cmd++`, `Cmd+-` and `Cmd+0`), and remembers
  the size for each account.
- Opens links such as `ohdoo://open?url=https://company.odoo.com/odoo/sales`,
  when the address belongs to one of your accounts.
- Sends links that leave your Odoo to your browser.

It shows Odoo with the web engine of the system (WebKit on macOS, WebView2 on
Windows, WebKitGTK on Linux), so there is no second Chromium to download or
update. It runs against Odoo 18, 19 and 20.

## AI agents

Ohdoo is a server of the [Model Context Protocol](https://modelcontextprotocol.io),
which most agents speak. With your session and your permissions they can look for
records, read them, add them up by group, compare one in two accounts, see which page
you have in front and open a record in a tab. They cannot change anything in Odoo. For
macOS and Linux; not on Windows yet.

1. In the list of accounts, edit one and turn on "AI agents can read it". It is off
   for every account until you do.
2. Under the list, copy the command for Claude Code and run it, or copy the
   configuration and paste it where your agent keeps its own.
3. Ask, with the app open: "how much did we sell each month this year?", "what is
   different in this order between production and test?".

The list also shows the last things that agents asked for. What they read goes to the
company that runs the model, so think about which accounts you share.

## Security

- Odoo pages can call four commands (five on Windows and Linux, where shortcuts
  reach the app through the page): show a notification, open an address, print and
  say that the person is on that page. Each one is limited, checked against the tab that calls it, and
  available only to the address of that instance.
- The page that listens for an account whose tabs all sleep can call only the first
  of those commands, with the same limit. It cannot leave its instance, open a tab or
  a window, save a file, nor use the camera, the microphone or the location.
- When you ask for the fields of a record, the app reads them with your session from a
  page of its own, which has no code of Odoo and no permission in the app. The app has
  no way to write in Odoo, and it leaves out fields that look like a password or a
  token.
- AI agents reach the app through a socket that only your user can open, and only while
  you share an account. They ask through the same reader, which cannot write. They get no
  passwords, tokens or files, nor the models where Odoo keeps keys, not even with a
  search. What a record says can still try to fool an agent: it could then read other
  records of the accounts you share, and what it does with them depends on that agent.
- The app never reads or stores your password. Cookies stay in the profile of
  each account, and removing the account deletes them.
- The addresses and titles of your open tabs are saved on your disk, in a file
  that only your user can read.
- Plain `http://` is refused, except for `localhost`. Certificate errors cannot
  be skipped.
- No telemetry.

To report a vulnerability, see [SECURITY.md](SECURITY.md).

## Known limits

- "Sign in with Google" is not supported: Google refuses sign-in from embedded
  views. Use your Odoo user and password. For Microsoft, Okta and others, edit the
  account and add the site where you sign in, such as `login.microsoftonline.com`.
  If a page of the sign-in opens in your browser, add its site too.
- Passkeys on macOS need an Apple entitlement that the project does not have.
- Odoo calls may not work on Linux, where WebKitGTK lacks WebRTC.
- Notifications arrive only while the app is open.
- A page that shows thousands of rows at once takes a gigabyte or more by itself.
  The app frees it when you are not looking at it, but cannot make it lighter
  while you are.

## Build

You need [Rust](https://rustup.rs) 1.92 or later and the
[system packages that Tauri asks for](https://v2.tauri.app/start/prerequisites/).

```sh
cargo run
```

Shortcuts on macOS (on Windows and Linux, `Ctrl` takes the place of `Cmd`): `Cmd+T` new tab, `Cmd+W` close, `Cmd+Shift+T` reopen,
`Ctrl+Tab` next, `Cmd+R` reload, `Cmd+Shift+R` reload with the files of the page brought from the server again,
`Cmd+Shift+D` developer mode, `Cmd+Shift+I` fields of the record,
`Cmd+Shift+K` find a tab, `Cmd+F` find in the page, `Cmd+D` add to the favorites or remove, `Cmd+Shift+S` hide or show the tabs,
`Cmd+Shift+E` move them to the left or to the top, `Ctrl+Shift+PageUp` and
`Ctrl+Shift+PageDown` move the tab, `Cmd+Shift+L` two tabs side by side, `Cmd+Alt+L`
downloads (`Ctrl+J` on Windows and Linux).

On macOS the app can also open the links to your Odoo that you click in other
programs, such as a chat. Install it in Applications, start it once and choose it
in System Settings > Desktop & Dock > Default web browser. Links to your
instances open in a tab; the rest goes to the browser you had before.

Right-click a tab to reload, duplicate, pin, put to sleep or close it, to copy its
address, to open it in the browser, to open the same page in another account or to compare its
record with the one there. A
record is the same one there only if one database is a copy of the other. Pinned tabs go first and do not sleep by
themselves. Closing or putting to sleep several tabs at once leaves the pinned
ones alone, and also those with unsaved work.

To send the page you see in your browser to the app, save this as a bookmark.
Links need the installed app, not `cargo run`, on macOS:

```
javascript:location.href='ohdoo://open?url='+encodeURIComponent(location.href)
```

| Folder | Contents |
| --- | --- |
| `crates/core` | Rules for instances, navigation and tabs. No window needed. |
| `app` | Window, webviews and system integration. |
| `bridge` | The script that connects an Odoo page to the app. |
| `ui` | Tab strip and instance list: plain HTML, CSS and JavaScript. |
| `dev` | Disposable Odoo servers for testing. |

## Test

```sh
cargo test --workspace

# Drives the real app against local pages.
cargo run -p ohdoo --features selftest

# The same against a real Odoo. Needs Docker.
docker compose -f dev/compose.yaml up --detach --wait
SELFTEST_ODOO=http://localhost:19069,test19 cargo run -p ohdoo --features selftest
```

On macOS the keyboard checks need an unlocked screen and the bundled app; they
report `SKIP` otherwise.

Run them on your computer before you open a pull request: the checks on GitHub are
turned off.

## License

[LGPL-3.0-or-later](COPYING.LESSER), the license family of Odoo Community.
