- **`nika:chart`'s `data.path`, `nika:image_fx`'s input and `nika:image_generate`'s
  edit inputs are read the way `nika:read` reads.** The path is judged again
  against `permits.fs.read` when the file is opened, the file is read through
  the backend's pin (a symbolic link as the last component is resolved and its
  target judged), and a withheld credential store is refused. A refusal keeps
  its code (`NIKA-SEC-004`, `NIKA-AUTH-012`) instead of reading as the tool's
  own read failure. Under a declared boundary, a backend with no pinned read
  (a virtual fs, an embedder's own) now refuses these reads as it already
  refused `nika:read`'s, naming the missing pin. Writing an output and reading
  back the output a call names are unchanged.
