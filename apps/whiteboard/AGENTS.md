# Operating this board

> [!IMPORTANT]
> **Reference only.** This is a frozen snapshot. Do not change its code, and do not operate or install a board from it
> unless asked to try this copy. Its commands act by default on a whiteboard that is already in use, so read the note
> at the top of [README.md](README.md) first. New work goes in `apps/canvas`. The text below is the original.

To start a board, draw, manipulate objects or translate a user's spoken instructions, read `QUICKSTART.md`, then the public vocabulary in `DRIVER.md`. Operate through `boardctl.py send` and inspect with `boardctl.py state`. No renderer knowledge is required for board operation.

For implementation changes, `PLAN.md` contains the design contract and `VERIFICATION.md` records checked behavior. Preserve the separate prototype and saved scenes. Exercise both model/engine tests and the isolated browser sequence test when changing animation, selection, persistence or physics.
