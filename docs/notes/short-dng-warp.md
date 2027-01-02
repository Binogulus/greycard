# Skip unused terms in DNG distortion correction

`WarpRectilinear` uses four radial coefficients, through the sixth
power. Greycard stores them in the same array as `WarpRectilinear2`,
which can reach the fourteenth power.

If every coefficient above degree six is zero, the first eight steps
of Horner's rule leave the accumulator at zero. Check all planes once
per warp and skip those steps when possible. The remaining operations
stay in the same order, including the final division for a reciprocal
warp.
