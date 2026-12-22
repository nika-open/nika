- **The plugin's `monitor-new` recipe knows an entry by the id its feed
  gives, else by its link.** It used the link alone, so two entries on one
  link counted as one. A corrected title is not announced again, and a
  memory written by the earlier version still counts. A feed too slow to
  answer now ends like a feed that is down, `degraded: true` with nothing
  forgotten, instead of failing the run. The recipe also says when a person
  must answer at every run, and why.
