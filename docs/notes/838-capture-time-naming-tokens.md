# §838. Capture-time naming tokens

The import and export name patterns take `{hours}`, `{mins}`, and
`{secs}` as two digits each, and `{ms}` as three. They give a name
like `20261208-164530-007` without a date format to learn
([issue 382](https://github.com/jessolmstead/greycard/issues/382)).

Milliseconds come from the EXIF subsecond matching the capture date,
padded on the right or cut to three digits. Missing or invalid
subseconds are `000`, not invented precision; existing collision
handling still separates names that meet. Import uses the camera's
time; export applies the existing time shift and keeps the fraction.
An indexed export reads the file for `{ms}` because the index keeps
capture times only to the second. Other naming patterns keep the
index-only path. The extra metadata read can slow naming, especially
on a network drive.
