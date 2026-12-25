# Exact steps

Carries out steps such as "press left three times, wait a quarter of a second, take a picture" in the window that was in front when the order began. No model waits between them, so the timing is exact.

The [conversation service](../../service/converse) does this for the steps of an order.

```rust
let mut hands = Hands::new(open, |ended| println!("{}", ended.report));
hands.note_window(order);              // an order begins
hands.begin(worker, &[order], steps);  // "3 key presses, 1 picture done."
hands.stop(worker);                    // or stop_all()
```

**Nothing is done if**

- another window is in front than when the order began, or another program has that window now,
- it may be for one of several orders, and they began in different windows,
- you took over the keyboard or the mouse during a series, and this waited already or is for the same order or an older one. Only a new order can press keys again,
- the display took longer than 0.2 s to say which window was in front when the order began, because it can be another one by then,
- the whole series is too long, or has a key that the keyboard lacks,
- one of the steps needs permission: `Return`, typing, clicks, or anything in a terminal. The space bar does too, because it presses the button that has the focus, and that can be "Send". GRUVE cannot ask for that yet, so the whole series is declined, also its harmless steps,
- somebody stopped it while it waited for another series.

It ends in the middle if another window comes to the front, if you press a key or move the mouse, or if somebody stops it. The report then says how many presses were done. Pictures that were taken before are deleted, and it says that none came back. If one cannot be deleted, it names the file.

[`gruve-permit`](../permit) decides what is allowed, and [`gruve-desk`](../../deliver/desk) presses the keys. The window is judged right before the first press and after a wait at the beginning, not again before each press: a password field that appears in the same window during a series is not noticed.

**What counts as the same window:** the same number, process, program and class. A program that closes its window and opens another one with the same number is not noticed. If you change windows while the display is busy, within 0.2 s after the order began, the new one can count as the one in front.

`finish` ends everything and waits until every job has told its end, so that no picture is written afterwards.

Every job ends with `Ended`, also if the thread that does the work breaks. Only while the display does not answer at all, nothing ends.

`stop` and `stop_all` end the jobs that have begun. A worker can still answer later, and `begin` carries that out like any other job. So whoever calls it has to refuse steps for an order that was stopped.

`Ended` names the pictures. Whoever gets it has to delete the files, because they can show anything that was on the screen.

## Try it

Never on the display you work on. On a private one with a window in front:

```sh
cargo run --example steps -- :97 /tmp/pictures 1000 '[{"do":"key","key":"Left","times":3}]'
```

The tests play the desktop: `cargo test`.
