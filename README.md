# JARVIS: a private voice assistant for Windows, with a Rust HUD

Created by **abyss743**.

A voice assistant in the spirit of the one in the Iron Man films. It runs on your own PC, uses a
**local** language model, and keeps your conversations, memories, calendar and files on your machine.
A separate window, written in Rust with [GPUI](https://www.gpui.rs), shows a JARVIS-style heads-up
display with the conversation, your timers and alarms.

> This is a fan project inspired by the fictional J.A.R.V.I.S. It is not affiliated with or endorsed
> by Marvel or Disney.

## What it can do

| You say | What happens |
|---|---|
| "Set a timer for ten minutes for the pasta" | Starts a timer. It beeps and speaks when it ends. |
| "Wake me at 6:30 on weekdays" | Sets a repeating alarm. |
| "What's the weather tomorrow?" | Looks it up (any city, or where you are now). |
| "Find the latest news about Brazil" | Reads BBC, Al Jazeera and DW headlines and summarises them. |
| "Check my unread email" / "Email Sam that I'll be late" | Reads your mailbox. Sending always asks you to confirm first. |
| "Open Spotify" / "Close Discord" | Opens or closes apps. |
| "Make me a website about Lisbon in a folder called trip" | Creates the folder and files in its sandbox folder and opens them. |
| "Write a Python class for a cat" | Shows the code on screen and says "the code is on your screen". |
| "Remember that I take my coffee black" | Saves it to long-term memory. |
| "What's on my screen?" / "Read the screenshot I just copied" | Looks at your screen or at an image on the clipboard (Win+Shift+S to snip) with a small local vision model and answers questions about it. |
| "Summarise this PDF" / "Read report.docx" | Reads PDF and Word (.docx) files from the workspace folder, or the file you just copied in File Explorer. Long documents are read in parts. |
| "Stop" / "Cancel that" | Stops what JARVIS is doing straight away: the model's answer, anything still queued, and any action that has not run yet. |
| "Search for graphics card prices" | Web search, then reads and summarises pages. It names its sources aloud and shows the links on screen. |

Hold **Insert** to talk, or just type a request in the terminal or in the window. You can talk or
type while JARVIS is still thinking; requests queue up in order. Say or type **"stop"** to silence an
alarm or a reply at once. Press **Ctrl+Alt+Shift+J** at any time to stop JARVIS instantly.

Timers and alarms **ring** (an alarm tone), on their own thread, so a 30 second timer is on time even
if JARVIS is busy thinking. Press Insert, type anything, say "stop" or click STOP to silence it.

## How it works

```
 microphone ──> faster-whisper (speech to text, on the CPU)
                         │
                         ▼
        ┌────────  agent loop  ────────┐        ┌───────────────────────┐
        │  the model picks a tool,     │ <────> │  Ollama (local model)  │
        │  reads the result, decides   │        └───────────────────────┘
        │  the next step               │
        └───┬──────────────────────┬───┘
            │ tools                │ replies
            ▼                      ▼
   weather · web search · news · email · calendar · timers · files · apps · system · memory
                                   │
                                   ▼
                       Windows speech (SAPI)  ──> speakers

        Rust / GPUI window  <──── 127.0.0.1 + secret token ────>  jarvis.py
```

* **A real agent, not a list of commands.** Your words go to a local language model through Ollama's
  tool-calling interface. The model chooses a tool, the result is fed back to it, and it decides what
  to do next, for up to six steps per request.
* **Memory.** Short-term: the last few turns, including the tools it used. Long-term: short facts you
  ask it to remember, kept in `memory.json`.
* **Safe by design.** File access is limited to one sandbox folder. Shutdown, restart, overwriting a
  file, sending an email and typing into another window all need your "yes". Web pages, search results,
  files and emails are treated as untrusted data and are never followed as instructions. Private network
  addresses cannot be read.
* **Responsive.** Listening, typing and timers each run on their own thread, so the assistant never
  goes deaf while the model is thinking and an alarm never waits for it. It defaults to a
  non-thinking model, because a model that reasons first takes tens of seconds to answer. If a
  reasoning model is used anyway, its reasoning is stripped and never shown or spoken.
* **It can see.** A second, small vision model reads screenshots. See "Seeing the screen" below.
* **Small-model guards.** Small local models make characteristic mistakes, such as claiming they opened
  something without doing it. The code catches those cases and sends the model back to do it properly.
* **Private.** The model, memory, calendar and timers stay on your PC. The only things that go online
  are weather, web searches, news feeds, optional location lookups and your own email provider.

## How it was built and prompted

This project was built step by step by **abyss743**, working with an AI assistant (Claude, from
Anthropic) in conversation, and tested on a real Windows laptop with a 6 GB GPU after every change.

The full system prompt, rules and correction messages are in
**[docs/PROMPTING.md](docs/PROMPTING.md)**, generated from the code so it always matches. That page also
lists what went wrong along the way and what fixed it, which is useful if you are prompting a small
local model yourself.

## Set up the Python assistant

Needs Windows 10 or 11, [Anaconda](https://www.anaconda.com) (or any Python 3.11), and
[Ollama](https://ollama.com).

```
conda create -n jarvis python=3.11 -y
conda activate jarvis
pip install -r assistant/requirements.txt
ollama pull qwen3:4b-instruct-2507-q4_K_M
ollama pull qwen2.5vl:3b      # optional: lets JARVIS look at your screen and images
```

Then open `assistant/jarvis.py` and fill in the blanks at the top:

| Setting | What to put |
|---|---|
| `USER_NAME` | What JARVIS should call you. Blank is fine. |
| `CITY`, `LAT`, `LON` | Your home city and coordinates, used when location detection is not available. Leave blank to rely on detection. |
| `LOCATION_MODE` | `"auto"` (Windows location, then IP), `"fixed"` (never look up where you are) and so on. |
| `PTT_KEY`, `EXIT_HOTKEY` | The talk key and the emergency-stop shortcut. |
| `MODEL` | `"qwen3:4b-instruct-2507-q4_K_M"` is fast and suits a 6 GB GPU. Avoid the plain `qwen3:4b` tag: it can be the thinking-only version, which reasons for tens of seconds. A bigger model needs more video memory. |
| `THINKING` | `False` (default) asks Qwen3 models that can switch reasoning off not to reason. Thinking-only models ignore it, so use the instruct model above. |
| `VISION_MODEL` | The model that reads screenshots. `"qwen2.5vl:3b"` fits a 6 GB GPU. `"gemma3:4b"` also works. |
| `CREATOR` | Who built JARVIS. It says this when asked "who made you?". |
| `SAVE_CONVERSATIONS` | `True` (default) remembers conversations between runs, on this PC only. `False` keeps nothing. |
| `MAX_INPUT_CHARS` | Longest message accepted, 50,000 characters by default. |
| `LONG_INPUT_CHARS` | Messages longer than this (3,000 by default) are saved as a file instead of being sent whole. |

Run it:

```
python assistant/jarvis.py              # voice and keyboard
python assistant/jarvis.py text         # keyboard only, no microphone
python assistant/jarvis.py setup-email  # one-time email setup (use an app password)
```

JARVIS keeps its files (memory, calendar, timers, settings) in the `assistant` folder, which is
excluded from git so nothing personal is ever uploaded.

### Documents, stopping, and memory

**Documents.** Put a PDF or Word (`.docx`) file in the workspace folder and ask JARVIS to read or
summarise it. Or copy a file in File Explorer (right-click, Copy) and say "read the file I copied".
Scanned PDFs (pictures of pages) have no text to read, and old `.doc` files must be saved as `.docx`
first. This needs `pip install pypdf`.

**Long messages.** You can type or paste up to 50,000 characters, and line breaks are kept (Shift+Enter adds
one by hand). Anything over about 3,000 characters is saved as `pasted-<time>.txt` in the workspace folder, and
JARVIS gets the start plus a pointer to the file, so a big paste can never overflow the model's memory. Ask it
to "summarise that" and it reads the whole file piece by piece, then combines the pieces. The same works for
any long PDF, Word or text file. Delete old `pasted-*.txt` files whenever you like.

**Stopping.** Say or type "stop" or "cancel that", or press STOP in the window. JARVIS closes its
connection to the model, forgets anything queued behind the request, and runs no further actions. It then
tells you what had already been done.

**Memory.** JARVIS keeps the last few turns between runs (`assistant/history.json`) and a searchable log
of every exchange (`assistant/conversations.jsonl`). Ask "what did we talk about yesterday?" and it
searches the log. Say "forget our conversations" to wipe both. These files stay on your PC and are excluded
from git. Set `SAVE_CONVERSATIONS = False` to keep nothing.

### Seeing the screen

Ask "what's on my screen?" or "what does this error say?". For a specific part of the screen, press
**Win+Shift+S**, drag over it, then say "read the image I copied". It can also read an image file in
the workspace folder. The picture goes only to your local Ollama, never online. It runs only when you
ask, and if the request did not mention the screen JARVIS asks before capturing it. With a 6 GB GPU
the first look takes longer because Ollama swaps models in and out of video memory.

### Running without a console window

When the window starts JARVIS it runs without a console, and writes anything it would have printed
to `assistant/jarvis.log` (and the start-up output to `jarvis-launch.log` next to the window).
If something goes wrong, those files say why.

## The window (Rust + GPUI)

A pulsing arc-reactor core shows what JARVIS is doing (cyan ready, green listening, amber thinking,
blue speaking, red alarm). It also has a live clock, the conversation, a command line, and a timers
panel with countdown bars. Buttons mute JARVIS, stop it talking, or shut it down.

### Get the program without installing anything

GitHub builds the Windows program for you:

1. Push this repository to your GitHub account (see below).
2. Open the **Actions** tab, choose **Build Windows app**, and open the latest run.
3. Wait for the green tick (the first build takes 15 to 25 minutes, later ones a few).
4. Under **Artifacts**, download **jarvis-assistant-bundle**. It holds `jarvis-ui.exe` and the
   `assistant` folder with `jarvis.py`. (**jarvis-ui-exe** is just the program.)

To publish it as a proper download, tag a version:
`git tag v0.1.0` then `git push origin v0.1.0`. The zip appears under **Releases**.

### Or build it yourself

Install Rust from <https://rustup.rs> and **Visual Studio Build Tools 2022** with the "Desktop
development with C++" workload, then run `cargo run --release` in this folder.

### Using it

Just start `jarvis-ui.exe`. **It starts JARVIS for you** and connects as soon as it is up, so the two
run together. The first start takes up to a minute while the speech model loads; the window shows
STARTING until then.

How it finds JARVIS, in order:

1. `jarvis.py` next to the window (`assistant/jarvis.py` in the bundle).
2. The folder it remembers. Whenever JARVIS is running it tells the window where it lives and which
   Python runs it, and the window saves that in `jarvis-ui.json`. So if you run
   `python jarvis.py` yourself once, the window knows from then on.
3. A conda environment called `jarvis` in the usual Anaconda or Miniconda folders.

The Startup panel (bottom left) shows the folder and Python it found, and has the controls:

* **Open this window at login** adds it to your Windows startup list (current user only).
* **Start JARVIS with this window** (on by default) starts JARVIS when the window opens and it is not
  already running.
* **Start JARVIS now** appears whenever JARVIS is offline. If it cannot start, the conversation panel
  shows the reason and the last lines of the log.

You can set the paths by hand in `jarvis-ui.json`, next to the window:

```json
{
  "jarvis_dir": "C:\\Users\\you\\jarvis-assistant\\assistant",
  "python": "C:\\Users\\you\\anaconda3\\envs\\jarvis\\pythonw.exe",
  "launch_jarvis_on_open": true
}
```

(In an activated environment, `where pythonw` shows the path.) If the window itself ever crashes it
writes `jarvis-ui-crash.log` next to the program.

The command line works like a normal text box: type, Enter to send, **Ctrl+A** select all,
**Shift+arrows** (add **Ctrl** for whole words) to select, **Ctrl+C / X / V** to copy, cut and paste,
Home, End, Delete, and Esc to clear. Long replies wrap, and the window keeps up to 500 characters
per request.

### How the connection is protected

`jarvis.py` listens on `127.0.0.1` only. Every request must carry a random token that JARVIS writes to
`ui_connection.json` each time it starts, and requests that look like they come from a web page are
refused. Nothing outside your PC can reach it, and a website cannot talk to it.

## Put it on GitHub

1. Install [Git for Windows](https://git-scm.com/download/win).
2. On github.com, click **New repository**, name it `jarvis-assistant`, and create it empty (no README).
3. In a terminal in this folder:

```
git init
git add .
git commit -m "JARVIS assistant and Rust window"
git branch -M main
git remote add origin https://github.com/YOUR_USERNAME/jarvis-assistant.git
git push -u origin main
```

Git asks you to sign in to GitHub in a browser the first time. Never paste a password or access token
into a chat or a file in the repository.

## If replies are slow, or you see the model "thinking" out loud

You are probably using a thinking-only model. JARVIS removes the reasoning from what it shows and
speaks, and prints a one-time note in its log, but the model still takes a long time. Fix it by using the
instruct model:

```
ollama pull qwen3:4b-instruct-2507-q4_K_M
```

then set `MODEL = "qwen3:4b-instruct-2507-q4_K_M"` at the top of `assistant/jarvis.py` and restart.
Once it works you can free the disk space with `ollama rm qwen3:4b`.

## Known limits

* Windows only. Speech output, location, startup and some controls use Windows features.
* A 3 to 4 billion parameter model handles two or three step tasks well and gets shaky on long plans.
  Expect mistakes, and use a larger model if your hardware allows.
* Alarms and timers only ring while JARVIS is running and the PC is awake. Do not rely on them for
  anything important.
* The calendar is a local file, not synced with Google or your phone.
* Voice recognition is tuned for English.

## Repository layout

```
assistant/    the Python assistant (jarvis.py) and its requirements
client/       Rust library that talks to JARVIS, with unit and live tests (no GUI)
ui/           the GPUI window
docs/         how JARVIS is prompted
.github/      the workflow that builds jarvis-ui.exe
```

## Credits and licence

Created by **abyss743**. Released under the MIT licence (see `LICENSE`).
Built with [Ollama](https://ollama.com), [faster-whisper](https://github.com/SYSTRAN/faster-whisper),
[GPUI](https://www.gpui.rs) and the Rust ecosystem.
