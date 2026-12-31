# laz 0.9.3 with corrections for damaged files

This is the library [laz](https://github.com/tmontaigu/laz-rs) 0.9.3 from crates.io, licensed under Apache-2.0, without its tests, benchmarks and examples.

Changed for PointCloud View, marked with that name in the sources:
- `src/las/gps.rs` and `src/las/point6.rs`: when GPS times are damaged, both decoders called themselves without end, which ended the whole program (stack overflow). They now stop with an error after 8 steps. A valid file never needs more than one.
- `src/decoders.rs`: a place outside of a table is an error now, not a panic.
- `src/las/utils.rs` and `src/laszip/chunk_table.rs`: sizes from a damaged file could ask for many gigabytes at once, which also ended the program. Memory is now only taken for data that is really there.
