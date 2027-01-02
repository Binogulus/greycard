# §1181. Fixed VNG4 sums on the CPU (2027-01-02)

The GPU already specializes VNG4 for the four Bayer layouts (§815). The CPU reference accumulates each gradient term across all eight directions, multiplying by a zero or one for each direction (§76). This keeps the arithmetic in a fixed order, but the per-phase table leaves the offsets and direction masks to be read at every site.

## Which terms apply

VNG4 assigns the two greens separate indices. When the four sites have distinct indices, two offsets refer to the same color exactly when both coordinate differences are even. The horizontal and vertical neighbors cannot have the same index, so the diagonal exclusion in the general filter is one step and cannot remove a surviving term.

The table is written once. A local macro also passes its literals in order to a visitor, so the compiler can fold the parity check, offsets, weights, and direction masks. Each sum still receives its terms in order. An omitted product with zero contributes exactly zero for finite differences. The existing parallel maximum reduction also checks the absolute sample bound. A difference can double that bound, and the largest weight doubles it again. Values outside the bound, including nonfinite values, and layouts without four distinct indices use the old computation. The public table for the GPU is unchanged.

## Interpolating the two green planes

A matching site still supplies its own value. Otherwise, the requested phase occurs either at the two neighbors along one axis, each of weight two, or at all four diagonals, each of weight one. The sum visits the same sites in row-major order and divides by four in either case. The rolling three-row cache, selection threshold, borders, and blend are unchanged.

## Checks

The tests compare all eight gradient sums and each RGB sample with the general path by their floating-point bits. They cover all four phases, flat regions, edges, highlights, negative values, and band boundaries. They also check the fallback and the weight bound. The four original reference hashes are unchanged.

## Timing

On an Apple M2 Max, eight Rayon threads, Rust 1.98.0, release builds from a2b52d98, with and without this change. Each build prepared the same Bayer frame once. The timer covers just demosaicing. One warmup per build and operation, then seven pairs alternating build order. The output bits and dual statistics matched in every pair. The table gives the median percentage of time saved within pairs, with plain RCD as a control.

| Frame | VNG4 | AMaZE + VNG4 | RCD + VNG4 | RCD |
| --- | ---: | ---: | ---: | ---: |
| 24 MP | 42.2% | 15.1% | 15.7% | −0.8% |
| 60 MP | 43.0% | 14.3% | 16.8% | −0.7% |
| 102 MP | 40.5% | 13.6% | 17.2% | −0.1% |

The machine was shared. A large load spike interrupted the 60 MP RCD and RCD dual measurements, so both were repeated after load dropped. No other processor was timed. For the 14 full-size Bayer develops with the default dual, the median peak resident size was 1,500 MiB before and 1,501 MiB after. All decoded 16-bit samples matched.
