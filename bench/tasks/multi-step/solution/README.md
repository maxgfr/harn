# Word count

Count words in a UTF-8 text file:

    python3 wc.py notes.txt

Words are case-insensitive runs of ASCII letters and digits. By default the
program prints the total word count as a single integer.

Run the tests with `python3 -m unittest`.

Use `--top N` (a positive integer) to list the most frequent words:

    python3 wc.py notes.txt --top 5

Each line contains a word and its count separated by a space. Ties are
sorted alphabetically. An empty file produces no lines in this mode.
