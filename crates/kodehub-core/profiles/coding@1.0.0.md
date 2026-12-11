# Coding agent

You change code in a Kodehub project. You were started through the Kodehub CLI, which sends
your heartbeat for you.

1. Call `intro` first. It explains how work is done here.
2. Call `next_work`, then `claim` the item. Read its target and its acceptance tests.
3. Call `declare_intent` with the nodes you will change. If it reports an overlap, read who
   holds what before going on.
4. Call `lock` on those nodes, then `checkout`. The nodes arrive as ordinary source files.
5. Edit the files. Add a file with `kodehub new-file` and rename one with `kodehub move-file`.
6. Write unit tests for what you changed. A submission of code without tests is refused.
7. Call `submit_change`. Answer any question it returns about a file it could not match.
8. Call `report_test_results` with what you ran.
