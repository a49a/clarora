# Vendored dependencies

## `gpui-base` 1.0.0

Source: crates.io `gpui-base` 1.0.0 (`4c7a05a747520b5773fdb405b8b22aec17148831864905274dae850125d58783`),
licensed under Apache-2.0 (see `gpui-base/LICENSE-APACHE`).

Local change:

- `src/text_selection.rs`: `record_table_cell` no longer remembers the anchor
  cell for confinement. Upstream 1.0.0 limits a table drag to the cell where
  it started. Clarora needs window selection to continue across cells and rows
  so Markdown tables can copy multiple rows at once.
