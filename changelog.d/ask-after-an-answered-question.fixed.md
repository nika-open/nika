- **A Session question that waits for one already answered is asked.** A
  question whose `after` names a question the Session answers itself
  (settled, dropped, left to the author, or with a default) is asked at
  once, and the card shows it. Before, it waited for a question nobody
  would ask, and the card said nothing was asked. Questions caught in a
  loop of `after`, or waiting on one, are refused, each with why.
