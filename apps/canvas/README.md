# GRUVE Canvas

A viewport a voice assistant can paint on while you talk to it. You say what you mean; it draws, and you change the drawing by asking.

![A board with numbered cards, links and notes](docs/board.png)

```sh
cargo run --release      # http://127.0.0.1:8790
```

The assistant is not connected yet. Until then, edits can be sent by hand:

```sh
curl http://127.0.0.1:8790/guide                                    # the vocabulary
curl -H 'content-type: application/json' http://127.0.0.1:8790/edit \
  -d '[{"op":"open","surface":"a","module":"board","title":"Ideas"},{"kind":"note","text":"Hello"}]'
curl http://127.0.0.1:8790/look                                     # what is there, in words
```

## Design

**Surfaces and things.** The canvas holds surfaces. A surface is painted by one module and holds *things*: a card, a link, later a bar or a task. Everything about addressing, checking, undo, storage and animation works on things and is shared by all modules.

**Every thing has a number.** The assistant names things by an id it chose. A person says the number on the screen: "move 3 below 7". The numbers stay with their things and are never reused, so pointing with a mouse is optional.

**One kind of change.** The assistant, a dragging hand and a script all send the same edits. A batch applies completely or not at all, and an error says what would have worked, because its reader is a model that will try again.

**A module is a function from things to shapes.** It declares its vocabulary and returns a display list ([`scene.rs`](src/scene.rs)). One painter in the browser animates from any list to the next, so a module needs no frontend code. To add one, implement [`Module`](src/modules/mod.rs) and add it to `ALL`; the assistant's guide is generated from the declaration.

**Layout happens in Rust.** Text is measured with the font files the browser uses. The assistant can therefore know where everything is without a browser, and says what belongs together instead of computing coordinates.

**Things stay where they are.** New things are fitted in around the old ones. Only a person, or a request to tidy up, moves what has been placed.

## In the viewport

Drag things to move them, drag the background to pan, scroll to zoom. `N` shows the numbers, `F` or a double click brings everything into view, `Tab` goes to the next surface, `Ctrl+Z` undoes, `T` changes the theme.

The server listens on this machine only and refuses requests from other websites. The canvas is saved in `~/.local/share/gruve/canvas.json` after every change.

The fonts in `web/fonts` are Figtree and Newsreader, under the SIL Open Font License.
