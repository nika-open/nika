- **An unwind task that already ran is no longer reported cancelled when the
  run stops.** At the operator's Stop or the budget's, every task with no
  record used to settle `cancelled`, unwind tasks included, even one whose
  cleanup had already run. A stop now settles only the tasks that had not
  started: an unwind task gets a record only when a changed world kept it
  from starting (`cancelled` · `world_changed`), and otherwise keeps none, as
  in a run that ends without a stop.
