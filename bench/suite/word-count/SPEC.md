# word-count: count generated words in a map

Make N words from the generator, count how often each occurs, and find the most frequent one.
Seed 42.

## Words

Every draw here is `d(k) = floor(next() / 65536) mod k`, not `r(k)`. Each is exactly one `next()`.

The 16 syllables, by index:

| 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 12 | 13 | 14 | 15 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `ka` | `to` | `mi` | `ra` | `ne` | `su` | `lo` | `pe` | `di` | `an` | `ve` | `qu` | `zo` | `ib` | `et` | `or` |

For each of the N words, draw `parts = 2 + d(3)`, then `parts` times a syllable index `d(16)`. The
word is those syllables in the order drawn, with nothing between them: 4, 6 or 8 letters.

## Counting

Count the words in a map from the word's text to an integer. The key is the text itself, not a
number that stands for it. Each word is made as text and counted before the next is drawn; the words
are not kept in a list. Memory is proportional to the number of distinct words, at most 69,888.

## Result

After the last word, go through the map and find the word with the highest count. Of words with the
same count, the smallest in alphabetical order wins.

## Output

    <distinct> <word> <count>

`distinct` is the number of different words, `word` the most frequent one and `count` its count.

## Checks

The first three words are `ansusu`, `suibneto` and `nemiet`.

N = 3:

    3 ansusu 1

Small N = 1000:

    811 pezo 5

Full N = 10000000.
