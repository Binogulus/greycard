# §841. Texture's edge guard loosened

**What was wrong.** Three users found Texture +100 near invisible on
fur and feathers at 1:1. The guided filter's epsilon (§103) was the
cause, not the radius (4 px at 45 MP, periods of 2 to 16 px) or the
gain. At 0.05 stops², any 9 px window with more than a fifth of a
stop of standard deviation counted as an edge. Grass, needles, and
branches at 1:1 have 0.25 to 0.33 stops, so a third to under a half
of their detail reached the band, while flat grain went in whole.
Measured on 100% crops at +100, amplitude at 2–4 px: grass,
conifer, and branches +27 to +36%; hair and knit +76 to +79%;
midtone grain +99%. Texture lifted the grain nearly four times as
much as the grass.

**What we changed.** Epsilon 0.25, gain unchanged. Strong fine detail
now gets about twice the lift (grass, conifer, branches +50 to +61%
at 2–4 px; hair and knit +90 to +92%); grain gets what it got
(+99%). A soft knee of half a stop (as Structure's) takes the band
first, since at the wider epsilon an isolated point is no longer
protected. A pixel three stops over its field, at +1, on a small
picture (radius 2): 0.36 stops before, 1.21 at the new epsilon
without the knee, 0.49 with it. So the change raises a glint's lift
from 0.36 to 0.49 stops there. At a 45 MP frame's radius of 4 the
same glint went 0.93 before, 2.06 without the knee, 0.50 with it.
Hard edges barely touch the knee.

**Negative Texture moves too.** Negative amounts now smooth strong
fine detail more, symmetric with the positive side, mostly from the
epsilon. At −100 on 100% crops, 2–4 px amplitude: grass −21% before,
−42% now; conifer −22% and −41%; knit −66% and −85%. Against the old
op, at −100: up to 0.17 stops on a strong grating, 0.09 to 0.12 at a
four-stop edge, 0.03 on noise of a tenth of a stop; half of each at
−50.

**The price.** Edges are less protected, so the halo at a hard edge
grows by more than the lift does: overshoot past the local range at
a plane's edge, p99, 0.05 → 0.14 stops at +50 and 0.12 → 0.32 at
+100. A gain of 1.25 was tried and set aside: it lifted grain with
the fur, and its halos were larger still (0.41 at +100).

**Keys.** Process 8, with the edited pictures' recipes raised
(0x800f, 0x8010), so thumbnails and previews made with the old
Texture are made again. `DEVELOP_RECIPE` stays: the Detail section
comes after the full develop's masks' tap.

**Open.** A denoised deep shadow (a night sky at −9 stops) has its
residue doubled by +100, before and after the change, since that
residue is under either epsilon. A shadow fade like Clarity's would
hold it.
