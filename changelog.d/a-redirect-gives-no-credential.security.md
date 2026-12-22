- **A redirect never gives a request its credential.** The user name and the
  password written in a `Location` are left out of the next request on every
  origin, the one that answered included. The ones a workflow writes in its
  own `url:` still go with a relative redirect.
