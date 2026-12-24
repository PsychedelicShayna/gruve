# OpenRouter

One open connection to [OpenRouter](https://openrouter.ai), with the key that `gruve` stored at the sign-in. The [judge](../../converse/judge) asks its questions over it, and [spoken orders](../../shape/orders) are repaired over it.

- **Asked once.** Nothing is repeated, and nothing is sent on to another address.
- **Errors name a kind of problem**, such as "sign-in" or "network". They never contain what was asked or what the service wrote.
- **The key is refused** if somebody else could have read or changed its file. It cannot be printed.
- **To withdraw a question**, drop the future.

With the feature `stand-in`, tests get a service on a local port that gives the answers they want. The connection is tested where it is used, in the judge:

```sh
cargo test --features stand-in
cd ../../converse/judge && cargo test
```
