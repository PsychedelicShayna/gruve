# Gate

A proxy that lets a program reach the public Internet and nothing else. It is for a worker that reads web pages for you.

**Nothing uses it yet.**

A page can send such a worker to this PC or to your router: with a link, with a redirect, or with a name that leads there. NeoPi, which runs the workers, follows a redirect without asking anybody. So all of its connections go through the gate, which finds out the address itself and connects to exactly that one.

```rust
let gate = Gate::open(None).await?;
gate.guard(&mut command);   // sets the variables for a proxy, and removes those that lead around it
```

- **Closed:** this PC, your network at home, Tailscale, addresses between you and your provider, and everything else that is not public. So is every address that shares the first three groups with your public IPv6 address, because it can stand in your network, also in one for guests. A few special services with reserved addresses are public in truth and closed here as well.
- **Open:** every public address, on every port. The gate does not judge pages and cannot look into encrypted ones.
- **One exception** can be named when it opens, for a model that runs on this PC. A page could then send the worker there too.

**Not closed:** your router under its own public address. A page's server knows that address, because you came from there, and many routers answer to it from inside. The gate cannot tell it from any other address. What it lets through there is a request without your sign-ins.

The answer is `403` for an address at home and `502` if a server cannot be reached.

It is a wall only for a program that uses its proxy. It does not stop one that wants to get around it.

A connection ends after 15 minutes in which nothing goes through. Once one side has hung up, 30 such seconds are enough. An unencrypted request gets one answer and then a new connection.

Other programs on this PC can use the gate as well while it is open. It gives them nothing that they could not reach themselves.

The tests never leave this PC: `cargo test`.
