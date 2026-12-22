- **`nika serve --workflows` refuses a folder outside the project.** The served
  folder is the project root or a folder inside it. One that is elsewhere, or
  whose path cannot be named from the project root, is refused at launch with
  what to do, before any listener is bound.
