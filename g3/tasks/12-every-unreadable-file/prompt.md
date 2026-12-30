# Name every file that cannot be read

When several files cannot be read, the program names one. Whoever sets up the input then finds the
next one on the next run.

The message now names all of them: `cannot read catalog.txt, usage/b.txt, usage/c.txt`.

- The order is `catalog.txt`, `accounts.txt`, then the usage files in their order, separated by a
  comma and a space. When `usage` is there but is not a directory, `usage` stands in the place of the
  usage files.
- So no file that cannot be read stops the reading of the others.
- With one such file the message is as before. Problems in the files that could be read are not
  printed.

Whoever calls the reading of the input gets every such file as data, not as one text.
