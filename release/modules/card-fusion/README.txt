Card Fusion for TERA Asura (protocol 376012)

In Toolbox chat (/8), use:
  fuse 1    Common cards
  fuse 2    Uncommon cards
  fuse 3    Rare (blue) cards
  fuse      Rare cards
  fusestop  End the entire run, including any pending table restart

Close the manual Random Fusion window before starting. The mod fills its own
table with the largest eligible stacks of four distinct card types. Each type
must have 20 registered copies, and you need four free inventory slots.

The smallest selected stack sets the batch size. Only confirmed successful
fusions count. When the batch ends or the server reports zero remaining,
the mod closes its table, waits for closure and updated inventory, then
rescans the bag and pockets and opens a fresh table if another set exists.
A rejection or unconfirmed request stops the run.

Use cardfusion register to register fragments and cardfusion stop to stop
the active card operation.
