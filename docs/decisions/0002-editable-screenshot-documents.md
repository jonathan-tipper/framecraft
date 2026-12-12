# ADR 0002 · Embed source pixels in editable screenshot documents

Status accepted. Date 11 December 2026. Framecraft maintainers own the format contract. Revisit it if an editor document needs multiple independently addressable assets.

## Decision

A standalone `.framecraft` document holds one RGBA8 source image and its committed crop, ordered annotations and framing. The source is the exact selected capture or decoded import. The document stays editable after moving it or closing the app. [Issue #33](https://github.com/jonathan-tipper/framecraft/issues/33) · [Copy and save](https://github.com/jonathan-tipper/framecraft/issues/42)

Linked files or PNG/JSON sidecars add missing-source and partial-update cases. A ZIP package would suit several assets and adds another container dependency for this single-image document. A short header, JSON and PNG use the existing local codec and compositor.

## v1 bytes

| In order | Contents |
| --- | --- |
| File marker | 8 ASCII bytes `FRAMEDOC` |
| Version | Little-endian `u32` with value 1 |
| JSON length | Little-endian `u32` byte count |
| Edit record | UTF-8 JSON with source-pixel `crop` or null, an ordered `annotations` array tagged by `kind`, and `style` with padding, radius, shadow and theme |
| Source | Lossless RGBA8 PNG ending at EOF |

Use the existing renderer bounds with a 64 MiB edit record cap and 512 MiB file cap. Confirm a complete PNG end chunk as well as decoding the pixels. Unknown versions need a compatible app. Future readers can migrate old data in memory and write a new version on an explicit save.

## Durability and sharing

Sync a private stage in the destination directory before publication. New saves use no-clobber publication. Save on an open document replaces it atomically. Record a published path even if subsequent directory sync fails. The editor tracks the editable revision separately from exports.

Crop and redaction retain their underlying pixels in the document. Copy, drag and PNG export from the editor use the shared renderer. Users manage the file in their chosen destination.

Verify exact source bytes and render parity through the v1 fixture and edited round trips, including moving the file and editing again after restart. Exercise malformed data, different versions and failed publication. The implementation is in [editable_document.rs](../../src/editable_document.rs).
