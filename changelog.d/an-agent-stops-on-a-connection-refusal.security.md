- **An agent stops on the refusal of a project connection.** A tool call
  refused with `NIKA-SEC-017`, `NIKA-SEC-018` or `NIKA-SEC-019` fails the
  task at once, as the other security refusals do: an agent that read the
  refusal and went on another way now fails.
