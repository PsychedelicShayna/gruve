# Feeds

An experiment, switched off unless the canvas is started with `--feed NAME=PROGRAM`.

A feed is what other people or programs wrote: a group chat, the answers of an agent. The canvas shows it beside the
boards, one still page at a time, and rows of it can be copied to a board. A source is the program that prints the
messages. Each source here is a single file that needs nothing but [bun](https://bun.sh).

<!-- skeleton: the parts fill in the sections below. Each part writes only under its own headings. -->

## What the canvas keeps, and what it tells the assistant

<!-- sources -->

## Writing a source

<!-- sources: the line protocol, how a source ends and is started again, `check.js` for its tests -->

## played.js

<!-- sources -->

## npi-session.js

<!-- sources -->

## telegram.js

What is said in the Telegram groups a bot is in. The bot listens and never sends.

```
TELEGRAM_BOT_TOKEN=… gruve-canvas --feed 'team=bun feeds/telegram.js -1001234567890'
```

What you do, once:

1. Create a bot: write `/newbot` to [@BotFather](https://t.me/BotFather) in Telegram. It gives you a token.
2. Decide what the bot may see. By default a bot in a group sees almost nothing (commands, replies to it and
   messages that mention it). To let it see everything said there, either send BotFather `/setprivacy` and choose
   *Disable* **before** you add the bot to the group (a bot that is already in must be removed and added again), or
   make the bot an administrator of the group.
3. Add the bot to the group like any member. **Everyone in the group sees it join** and sees it in the list of
   members, where Telegram also says whether it has access to messages. Ask them first.
4. Put the token into the environment of the canvas as `TELEGRAM_BOT_TOKEN`. It is never given as an argument (the
   source refuses one) and the source never prints it; keep it out of scripts you share.
5. Start the canvas with the feed. Without a number the feed holds every group the bot is in and each sender is
   followed by the group's name; the canvas's log then names each group with its number once, as in
   `telegram: the group "Budget" is -1001234567890`. Give that number as the argument to show that group only.

What a bot cannot see, and the canvas therefore cannot show:

- **Nothing from before it joined.** A bot has no history. The feed begins when the bot is in the group and this
  source runs.
- **Little from while the source was off.** Telegram holds what a bot has not fetched for about a day and then drops
  it; what was already fetched is gone when the canvas ends, because the canvas keeps a feed in memory only.
- **Nothing at all in a group, if its privacy mode is on** and it is no administrator (step 2). The feed then stays
  empty without any error, because the API simply reports nothing.
- **No deletions.** The bot API does not say that a message was deleted, so a deleted message stays on the page. An
  edited message does arrive and replaces its row.
- Private chats with the bot and channels are left out on purpose. Of a picture or a file only its caption is shown.

How it ends: without a token, with a token Telegram does not accept, or when another program already reads the same
bot (one bot can be read from one place only), it ends with 2 and a sentence in the log, and the feed is not
connected. A network that fails is tried again by the source itself, after 1 s and then with longer pauses up to a
minute. `TELEGRAM_API` names another address for the bot API; the tests use it to talk to a stand-in on this machine
and never to Telegram.

## irc.js

What is said in one IRC channel. It joins under a nick, listens, and never says anything.

```
gruve-canvas --feed 'ops=bun feeds/irc.js irc.example.org:6697 canvas-of-sam #ops --tls'
```

What you do: pick the server (with `--tls` the port is 6697 unless you name one, without it 6667), a nick that nobody
else uses there, and the channel (the `#` may be left out). **Everyone in the channel sees the nick join and leave**,
every time the canvas starts and ends, so choose a nick that says whose it is.

What it cannot see:

- **Nothing from before it joined and nothing from while it was away.** IRC has no history; a network that replays
  some on joining is not asked for it.
- Messages sent to the nick itself and notices are left out; an action ("/me …") begins with `* `. Colours and other
  marks of IRC clients are taken out of the text.
- IRC messages have no time and no id: the time is when the line arrived here, and nothing can be withdrawn or edited.

Not supported: a password for the server or the nick (SASL, NickServ). A channel that needs a registered nick, an
invitation or a key refuses the join.

How it ends: a nick that is in use or not accepted, a channel that does not let it in, being removed from the
channel, and arguments that cannot be meant end with 2 and a sentence in the log; the feed is not connected until you
change something. A server that cannot be reached, closes, or says nothing for five minutes ends with 1, and the
canvas starts the source again after a pause, with a gap on the page where messages may be missing.
