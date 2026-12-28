# Standard library

Start with [Writing Ink](writing-ink.md). For example, put
`import "std:random" as rng;` after your `module` declaration. Call
`rng.weighted_v1(seed, slot, weights)` to choose an index. Handle `None`
explicitly. To look up its signature and failure conditions offline, run
`ink reference weighted_v1` or hover over the name in the editor.

The compiler reads the notes below alongside its own declaration index. Search
by function, type, module or a word from the explanation. A declaration here
may be a helper with preconditions normally checked by a higher-level function.
Prefer the checked constructors, such as `prepare`, before calling low-level
helpers. Use `ink targets FILE` to check your program on a particular backend.

## Find a module

| Task | Modules |
| --- | --- |
| Work with words, lists and bytes | [words](#stdwords), [lists](#stdlists), [bit_automata](#stdbit_automata) |
| Draw repeatable samples and rank candidates | [random](#stdrandom), [generation](#stdgeneration) |
| Handle input, resources and drawing | [application](#stdapplication), [render](#stdrender), [graphics](#stdgraphics) |
| Read or format data | [text](#stdtext), [json](#stdjson), [binary64_decimal](#stdbinary64_decimal) |
| Lay out measured text | [prepared_text](#stdprepared_text), [prepared_complex_text](#stdprepared_complex_text) |
| Perform numerical calculations | [math](#stdmath), [libm](#stdlibm), [remainder](#stdremainder), [trig](#stdtrig), [power](#stdpower), [approximation](#stdapproximation) |
| Differentiate and train | [autodiff](#stdautodiff), [neural](#stdneural), [learning](#stdlearning), [learning_session](#stdlearning_session), [policy_gradient](#stdpolicy_gradient) |
| Inspect a plan or forecast | [search](#stdsearch), [objective](#stdobjective) |

## std:words

- `min32` Return the smaller unsigned 32-bit word.
- `max32` Return the larger unsigned 32-bit word.
- `clamp32` Limit a word to the inclusive range from `low` to `high`. Reversed bounds produce `high`.
- `min64` Return the smaller unsigned 64-bit word.
- `max64` Return the larger unsigned 64-bit word.

## std:lists

- `sum32` Sum the words modulo 2³². An empty list sums to zero.
- `count32` Count 32-bit words and return the length as a `u64`.
- `prefix32` Return the inclusive running sums modulo 2³², one per input element.
- `sorted32` Sort unsigned 32-bit words in ascending order, preserving duplicates.
- `sum64` Sum the words modulo 2⁶⁴. An empty list sums to zero.
- `prefix64` Return the inclusive running sums modulo 2⁶⁴, one per input element.
- `sorted64` Sort unsigned 64-bit words in ascending order, preserving duplicates.

## std:bit_automata

- `Cursor` Track active literal prefixes as bits and the count of completed matches.
- `Literal` Hold one mask per octet, the accepting bit and the pattern length.
- `transition` Advance Shift-And prefix bits for one symbol mask, starting a possible new match.
- `step` Advance a cursor and reset its active bits on a match so occurrences cannot overlap.
- `literal` Compile a sequence of 1 to 32 octets. Return `None` for invalid length or a symbol above 255.
- `count_symbols` Count non-overlapping occurrences in an unpacked symbol list with the supplied masks and accepting bit.
- `octet` Read one byte of a word in low-to-high order using the low two bits of the lane index.
- `packed_step` Consume one byte at a word base and stride. A missing word reads as zero.
- `count_packed` Count non-overlapping matches in exactly `N` packed bytes with a word stride. Supply the actual byte length to exclude padding.
- `counts_columns` Count matches for each starting word index in a transposed buffer with stride `row_count`.

## std:random

- `version` Return the procedural sequence version, currently 1.
- `mix_v1` Scramble one 32-bit word with fixed shifts, XORs and wrapping multiplies.
- `word_v1` Read the word at a counter in a seeded sequence without advancing shared state.
- `stream_v1` Derive a repeatable stream seed from a parent seed and the exact UTF-8 bytes of a name. Keep the name stable across saves.
- `spatial_v1` Hash a seed and three ordered grid coordinates. Encode negative coordinates using their low 32 bits.
- `Trial` Hold a proposed random word and whether it passed the rejection threshold.
- `try_word_v1` Draw one word from the keyed counter and test it against an inclusive lower threshold.
- `below_v1` Sample a value in `[0, bound)` at a draw slot. Return `None` on a zero bound or after 64 rejected words.
- `weighted_v1` Pick a zero-based index in proportion to its integer weight. Zero weights never win. Return `None` for an empty, zero or overflowing total or an exhausted draw.
- `Sample` Hold the mutable pool of positions and a success flag for sampling without replacement.
- `sample_step_v1` Swap the next pool position with a random remaining position during a partial shuffle. Stop on a failed draw.
- `sample_v1` Sample distinct positions from `[0, size)` without replacement. Return `None` for `take > size`, a size above 1,048,576 or an exhausted draw.

## std:generation

- `Constraint` Identify a rule. A failed hard rule disqualifies a candidate. A passing soft rule adds its weight.
- `Candidate` Pair an authored tie-breaking key with one Boolean outcome per rule in declaration order.
- `Score` Record input index, key, validity, shape check, soft points and the IDs of missed rules.
- `Report` Keep every visited score, the best valid results and a flag for unvisited candidates.
- `Budget` Track the remaining work units and nesting depth of a generation stage.
- `Split` Return both the debited parent and a child budget. Continue the parent with its returned balance.
- `reserve` Transfer at most the requested units and reduce child depth by one. A parent at depth zero grants no work.
- `assess` Score one candidate. A length mismatch invalidates it, and a missing outcome counts as a miss.
- `precedes` Compare by descending points, then ascending key and finally ascending input index.
- `insert` Insert a valid score into a ranked list and retain at most `keep` places for a bounded input.
- `search` Visit a prefix, explain failures and rank valid candidates. Return `None` above 256 rules, 4,096 requested visits or 64 retained places. Check `truncated` for unvisited inputs.

## std:application

- `Size` Represent width and height in the units of the window or render surface.
- `Asset` Bind an application-visible name to a declared asset path.
- `Configuration` Declare an application ID, title, logical and render sizes, buffers and audio assets.
- `Key` Describe a key code, press or release and key-repeat status.
- `Point` Carry two floating-point coordinates or a movement delta.
- `Pointer` Report an optional absolute position and a relative movement.
- `Button` Report a pointer button index and whether it is down.
- `Wheel` Report horizontal and vertical wheel deltas with their unit mode.
- `Completion` Match a host request token to its returned bytes or error message in a later input.
- `Fault` Report the operation and message of a host error after a step.
- `Controller` Report connection or disconnection of a gamepad by its connection ID.
- `Control` Report a controller axis or button value by connection ID and standard index.
- `AssetStatus` Report whether a named asset is resident.
- `Event` Describe a basic input such as a key, resize, text, completion or close request.
- `ExtendedEvent` Add visibility, pointer lock, controller, asset, device and audio events to the basic input set.
- `Input` Group a step sequence number, elapsed time and ordered basic events.
- `TimedEvent` Pair an extended event with its monotonic timestamp in seconds.
- `TimedInput` Pass elapsed time and a sequence of individually timestamped events to a step.
- `Upload` Supply words for a named buffer. The host writes little-endian bytes.
- `Play` Describe a voice ID, audio asset, gain and looping mode.
- `Store` Request an application-local byte write by key and completion token.
- `Load` Request an application-local byte read by key and completion token.
- `Stream` Request a byte range of a declared asset with a completion token.
- `Volume` Describe a gain change for a playing voice.
- `Region` Specify a rectangle in physical render pixels, measured from the top left of the output.
- `Command` Describe a host effect to perform after a committed model transition.
- `Output` Return ordered commands and a flag telling the host whether to present the frame.
- `subview` Render again into the specified regions and present them with the base frame. Pixels outside those regions keep their previous values.
- `upload` Build a command to update a named buffer from 32-bit words.
- `upload_floats` Preserve the exact bits of each 32-bit float when building a buffer upload.
- `title` Request a change to the host window title.
- `pointer_lock` Request or release relative pointer capture. Observe the host’s lock event for the actual result.
- `cursor_visible` Request a visible or hidden pointer cursor.
- `quit` Ask the host to exit. A close event lets the application decide when to send this command.
- `play` Request playback of a named WAV asset with a voice ID, gain and optional looping.
- `stop` Request that the host stop the voice identified by `id`.
- `store` Save up to 256 KiB by application-local key. Match the completion by token in a later step.
- `load` Request stored bytes by key. Handle the result or error on the matching completion token.
- `output` Collect commands into a step result with an explicit presentation decision.
- `stream` Request 1 to 262,144 bytes at a byte offset into an asset and receive a later completion by token.
- `prefetch` Ask the host to make a declared asset resident before it is needed.
- `release` Ask the host to release a resident asset.
- `volume` Request a new gain for a voice by ID.

## std:render

- `TextureFormat` Select RGBA8 normalized or RGBA16 floating-point color storage.
- `Topology` Choose independent triangles or a triangle strip.
- `Resource` Specify a uniform, a read-only storage binding or a floating-point texture.
- `Texture` Name a temporary render target and choose its format and integer scale relative to output size.
- `Binding` Associate a named resource with a slot and make it visible to the selected shader stages.
- `Attachment` Describe a render target and how to initialize it from a color, a parameter or existing contents.
- `Draw` Specify vertex and instance counts, optionally reading the instance count from a packed list.
- `Pass` Combine vertex and fragment entries with topology, blending, attachments, bindings and a draw.
- `Frame` Declare temporary textures and render passes in execution order.
- `ViewportTexture` Set independent width and height scales for a temporary texture.
- `Viewport` Describe an integer rectangle measured in output-size units.
- `ViewportPass` Specify a pass with an optional rectangular drawing area.
- `ViewportFrame` Group independently scaled textures and passes with optional viewports.
- `ViewportFrameWithFallback` Supply a second frame for devices whose texture limits rule out the primary frame.
- `with_viewport` Copy an existing pass into a viewport pass with the requested drawing area.
- `clear` Start an attachment with a packed RGBA8 color.
- `clear_with` Clear an attachment using a named color parameter supplied by the adapter.
- `load` Preserve the target image from an earlier pass when this pass begins.
- `direct` Draw a fixed number of vertices and instances.
- `packed` Draw with the leading word of a named resident list as the instance count. Bind the same list as read-only storage.
- `indexed16` Draw an ordered list of triangle meshes using a draw packet and pairs of 16-bit indices packed into each word, low half first.


## std:depth

- `Depth` Disable depth, clear to begin a layer, write to continue it, or test without writing. Only equal target extents share depth.
- `Pass` Describe a render pass together with its depth mode.
- `Frame` Declare temporary textures and depth-aware passes in execution order.
- `PixelSize` Specify the width and height of a map in physical pixels.
- `SizedTexture` Describe a color attachment with either fixed or surface-relative dimensions.
- `SizedFrame` Combine fixed and relative textures in one depth-aware frame.
- `fixed` Make a texture at a fixed resolution that stays independent of surface resizing.
- `relative` Use a regular scaled render texture inside a sized frame.
- `layer` Copy an existing render pass into a depth-aware pass with the requested depth mode.

## std:graphics

- `sample_nearest` Load one texel at mip level zero using normalized coordinates clamped to the texture edges in a graphics block.
- `srgb_channel` Convert one linear channel to sRGB with a linear segment through 0.0031308 and a power curve above it.
- `srgb` Apply the sRGB transfer function independently to the three linear RGB channels.

## std:text

- `Text` Represent immutable UTF-8 text as an ordered list of string chunks.
- `empty` Create text with no chunks.
- `from_string` Wrap a string as a single text chunk.
- `append` Concatenate two lists of chunks, retaining their boundaries.
- `byte_length` Count UTF-8 bytes across chunks, returning `None` if the sum overflows a `u32`.
- `flatten` Join the chunks into a single string in order.
- `slice` Extract a half-open byte range after joining the chunks. Invalid UTF-8 boundaries or bounds give `None`.
- `find` Search the joined text from a byte offset and return the matching byte position when present.
- `insert` Insert a string at a valid UTF-8 byte boundary, returning the prefix, insertion and suffix as chunks.

## std:json

- `Json` Represent null, Boolean, number token, string, array or object in a recursive value.
- `Member` Pair a string key with a JSON value in an ordered object.
- `JsonError` Indicate which kind of JSON value an accessor expected.
- `null` Construct the explicit JSON null value.
- `boolean` Wrap a Boolean as a JSON value.
- `number` Wrap an exact number token as text. The caller supplies a valid token.
- `text` Wrap a string as a JSON string.
- `array` Construct an array preserving element order.
- `object` Wrap ordered members as an object. Validate keys at input boundaries.
- `lookup` Return the first matching member value. A present null yields `Some(Json.Null)`.
- `get` Look up a key. A missing key gives `Ok(None)` and a non-object gives `Err(JsonError.ExpectedObject)`.
- `members` Read the ordered members or return `ExpectedObject`.
- `elements` Read the array elements or return `ExpectedArray`.
- `as_text` Read a string or return `ExpectedString`. This accessor performs no coercion.
- `as_number` Read the original number token as a string or return `ExpectedNumber`.
- `as_boolean` Read a Boolean or return `ExpectedBoolean`.
- `put` Prepend one member and remove all earlier copies of its key.
- `set` Return an object with a single replacement member at the front or fail on a non-object.
- `remove` Exclude every occurrence of the key from an object, preserving other member order.
- `project` Keep members whose keys appear in the requested list, in original object order.

## std:binary64_decimal

- `Interval` Represent the rounding region of a positive binary64 value with exact integer distances and a decimal exponent.
- `Power` Carry the remaining exponent, squared factor and partial integer power.
- `Digit` Pair a decimal digit with the leftover numerator after division.
- `Search` Track a decimal coefficient and the rounding interval until an acceptable representation is found.
- `magnitude` Convert a small signed decimal exponent to its unsigned magnitude.
- `pow` Compute an integer power with a nonnegative exponent by repeated squaring.
- `multiply` Scale an interval’s numerator and both rounding margins by the same factor.
- `normalize` Move the scaled value one decimal place toward the range from one to ten and adjust the exponent.
- `interval` Build the exact rounding interval from the bits of a positive finite double.
- `digit` Extract a leading decimal digit by at most nine denominator subtractions.
- `inside` Test whether a distance lies inside a radius, including equality only for a closed boundary.
- `next` Extend the decimal coefficient by one digit and resolve rounding ties to an even coefficient.
- `digits` Write an unsigned 64-bit word as decimal text, including zero.
- `Digits` Track the integer still to convert and the decimal suffix already written.
- `add_digit` Prepend the least significant remaining digit and divide the integer by ten.
- `Decimal` Represent a positive decimal number as a coefficient times ten to a signed power.
- `remove_zero` Strip one trailing coefficient zero by raising the decimal exponent.
- `zeros` Return a string of up to 21 zeros for decimal padding. An excessive count gives an empty string.
- `display` Format the coefficient and exponent with fixed or scientific notation after removing trailing zeros.
- `positive` Format a positive finite double, searching at most 17 significant digits for a round trip.
- `finite` Return the shortest decimal token for a finite binary64 value, with either zero encoded as `"0"`. NaN and infinities give `None`.

## std:prepared_text

- `Data` Supply measured segment widths, flags, optional grapheme advances and adjustments for line edges and inline spacing.
- `Prepared` Keep checked simple text geometry, its fit tolerance and a traversal budget.
- `Cursor` Address a segment and a grapheme offset within it.
- `Line` Return the measured width and start and end cursors of a line.
- `Stats` Report the number of lines and maximum measured line width.
- `Layout` Pair a line count with the total height computed from a constant line height.
- `scalar` Read an optional numeric list at an index, defaulting to zero.
- `extra` Retrieve optional grapheme start adjustments for one segment.
- `kind` Read a segment’s break kind from the low four bits of its flags.
- `consumes` Decide whether to skip a leading segment, taking the start of the paragraph into account.
- `breaks_after` Test whether the segment kind permits a break immediately after it.
- `finite` Require all supplied geometry values to be finite.
- `sized` Check the length, finite values and million-entry limit of an optional geometry list.
- `Shape` Carry validity, work budget and the next segment index during preparation.
- `shape_step` Validate one flag and its optional grapheme data and charge their size to the budget.
- `checked_budget` Return the segment and grapheme work count for valid, bounded data with a finite nonnegative tolerance.
- `prepare` Validate externally measured simple text with a work limit between one and 1,000,000. Invalid inputs give an error.
- `valid` Recheck the prepared geometry and compare its computed budget with the stored value.
- `normalize_width` Treat NaN as unbounded width for paragraph layout.
- `limit` Add the fit tolerance to a width clamped below by zero.
- `Start` Track a cursor and completion flag while skipping consumable leading segments.
- `normalize` Advance from a segment boundary past leading breakable material. Preserve an interior grapheme cursor.
- `Graphemes` Track the next grapheme index, current line width and whether fitting has stopped.
- `fill_graphemes` Extend a partial line through grapheme advances until reaching its fit limit.
- `Tail` Track the trailing width adjustment, cursor and result while extending a line across segments.
- `tail_step` Try another segment, accounting for permitted breaks and edge trims on overflow.
- `step` Lay out one line from a normalized cursor, splitting by measured graphemes when needed.
- `line_from` Check a cursor and return the next line, `Ok(None)` at the end or an error for an invalid cursor.
- `Walk` Track the next line cursor, current paragraph statistics and completion.
- `walk_step` Advance one line and update the line count and maximum width.
- `walk` Traverse prepared lines within their work budget and return accumulated statistics.
- `stats` Measure line count and maximum width without retaining all line ranges.
- `Ranges` Accumulate lines in a buffer while traversing the remaining paragraph.
- `ranges_step` Append the next measured line and move the cursor to its end.
- `lines` Return every line’s start and end cursors and width in source order.
- `Count` Track completed lines, current width and whether the current line contains content.
- `CountGraphemes` Pair the line-count state with the next grapheme index.
- `count_fill` Fit a sequence of graphemes for the count-only pass.
- `count_graphemes` Update the count and position while splitting an overlong segment.
- `count_step` Incorporate a segment into a line count without building the line ranges.
- `line_count` Count lines at the given width, using full geometry traversal when there are overflow trims.
- `layout` Multiply the line count by the supplied line height and return both count and height.

## std:prepared_complex_text

- `HyphenRetreat` Select the width rule used when a discretionary hyphen no longer fits at a line break.
- `OpeningFit` Choose whether to test an opening edge before placement, after placement or in both positions.
- `HardBreakRetreat` Choose how far to back up near a hard break, using an item, a fitting position or the last grapheme.
- `Profile` Set tolerance and the rules for hanging spaces and tabs, hyphenation, zero-width glue, opening edges and hard breaks.
- `Items` Supply per-item overrides for hyphens, inline object edges, end stops and tabs.
- `Data` Combine measured geometry with a layout profile, optional item measurements, letter spacing and tab and hyphen settings.
- `Prepared` Hold validated complex text measurements and their traversal budget.
- `absent` Return the reserved index 4,294,967,295 marking an absent position.
- `scalar` Read an optional geometry value and default to zero at a missing position.
- `present` Test whether a numeric list was supplied, even if it has no elements.
- `values` Unwrap an optional list of measurements, substituting an empty list when absent.
- `kind` Extract the break kind from the low four flag bits at a segment.
- `breaks_after` Identify the segment kinds from 1 through 5 that allow a following break.
- `hangs_kind` Check whether this kind may extend past the fitted edge, using the tab policy for tabs.
- `nan` Construct the canonical quiet binary64 NaN used in geometry calculations.
- `negative_zero` Construct the negative-zero binary64 bit pattern.
- `minimum` Return the smaller geometry value, propagating NaN and preferring negative zero on a zero tie.
- `maximum` Return the larger geometry value, propagating NaN and preferring positive zero on a zero tie.
- `round_js` Round to the nearest integer with ties toward positive infinity. Preserve negative zero for small negative inputs.
- `tab_advance` Compute the distance to a tab stop subject to minimum advance and optional rounding in sixtieths of a unit.
- `item_tab` Compute a tab’s total width from its local or default stop, minimum, edge and measured base width.
- `opening` Read the opening edge for an inline item, with zero as the default.
- `halt` Test whether the current item is marked to stop at its end.
- `room` Read the hyphen allowance at an item or use the reserved width if no override applies.
- `finite` Require all supplied geometry values to be finite.
- `sized` Check optional geometry for a specified length, finite values and the allowed size bound.
- `valid_items` Validate the optional per-item arrays against the segment count.
- `Shape` Track accumulated work, validity and segment index during geometry checks.
- `shape_step` Check one segment’s flags, advances and extras and add its graphemes to the work budget.
- `checked_budget` Validate the profile, measurements and work limit together and return the work count on success.
- `prepare` Validate measured text for complex layout, allowing up to 1,000,000 segments and grapheme advances combined.
- `valid` Recompute the work budget from the geometry and compare it to the prepared budget.
- `Normalize` Track the next index, chunk boundary and availability of a usable line start.
- `normalize_step` Inspect one segment for a legal line start, including hard breaks and leading controls.
- `normalize` Find the next valid start, preserve a grapheme continuation or return `None` at the end.
- `Config` Keep the geometry, segment count, available width, fit tolerance and reserved hyphen width for one traversal.
- `config` Prepare width limits for a paragraph. Treat NaN as unbounded, clamp negative widths to zero and apply the profile’s tolerance.
- `Scan` Track ongoing width, break candidates, hanging material and the chosen end of a line.
- `Segment` Collect a segment’s break flags, start offset, leading gap, fit and paint advances for the current line.
- `next` Advance a line scan to its next segment.
- `stop` Record an explicit ending cursor and width and mark the line decision complete.
- `end_of_source` Finalize a scan at the source boundary, honoring a pending break or trailing trim.
- `stays_after_object` Inspect the next nonhanging segment after an object for a following tab.
- `segment` Compute the current segment’s advances and spacing using the line state and supplied geometry.
- `hang` Update the run of spaces or tabs that may hang past the fitted edge.
- `soft_hyphen` Consider a discretionary hyphen and its width when recording break opportunities.
- `pending_break` Remember a legal break and its measured width for use if later content overflows.
- `Fill` Track the scan, next grapheme and completion of an emergency line split.
- `fill_step` Try to fit one more measured grapheme into the available line.
- `fill` Place a bounded sequence of graphemes starting at the requested offset and spacing.
- `admit_first` Place the first segment with start adjustments and remember any legal break.
- `first` Process a new line’s initial segment or resume partway through a split segment.
- `place_empty` Decide whether an empty inline object fits under the current placement rules.
- `admitted` Incorporate a fitting segment, updating trims, cursor and pending break information.
- `retreat_object` Try an earlier line ending around an inline object according to the hard-break policy.
- `overflow_unbroken` Handle an overflowing unbroken run by testing retreat, a previous line end or a grapheme split.
- `overflow` Resolve an excessive width using the break, hanging, opening-edge and object rules.
- `with_content` Try to extend a nonempty line, choosing placement or overflow handling.
- `scan_step` Dispatch the next segment to the appropriate fitting, break or termination rule.
- `returns_hyphen` Test whether a pending soft hyphen requires retreat after accounting for contextual narrowing.
- `Terminal` Track the final spacing adjustment and whether the backwards scan has found a contributing segment.
- `terminal_step` Inspect one segment in reverse for a terminal letter-spacing adjustment.
- `terminal` Compute the spacing at the line end, taking split graphemes and hanging segments into account.
- `initial` Create an empty line scan at the requested start cursor.
- `finish_line` Resolve the final cursor, hyphen retreat, trailing spacing and painted width of a decided line.
- `step` Lay out one complex line under a work budget. Fail on exhaustion or a line that makes no progress.
- `line_from` Check the cursor and return the measured line beginning there or `Ok(None)` when no content remains.
- `Walk` Carry the cursor, line statistics and possible traversal error.
- `walk_step` Measure one line and accumulate line count and maximum width or retain the encountered error.
- `stats` Return line count and maximum width for the prepared paragraph, propagating any traversal error.
- `Ranges` Accumulate line ranges and retain the cursor, completion flag and possible error.
- `ranges_step` Add one measured line to the output buffer and continue from its end.
- `lines` Return measured lines with widths and cursor ranges in source order or the first layout error.
- `line_count` Count lines using the complex paragraph statistics traversal.
- `layout` Return the line count and its product with the supplied line height.

## std:math

- `abs_f32` Clear the sign bit of a 32-bit float while keeping all other bits.
- `min_f32` Return the smaller float. Propagate a canonical NaN and prefer negative zero on a zero tie.
- `max_f32` Return the larger float. Propagate a canonical NaN and prefer positive zero on a zero tie.
- `clamp_f32` Limit a float to the inclusive interval. Reversed bounds and NaN inputs produce a canonical NaN.
- `min_word` Select the smaller of two words of the same type.
- `max_word` Select the larger of two words of the same type.
- `clamp_word` Limit a word to inclusive bounds. Reversed bounds produce the upper argument.
- `length2` Compute a 2D Euclidean norm after rescaling by the largest component magnitude.
- `length3` Compute a 3D Euclidean norm after rescaling by the largest component magnitude.
- `normalise2` Return a 2D unit vector, or `None` for zero or nonfinite vectors.
- `normalise3` Return a 3D unit vector, or `None` for zero or nonfinite vectors.
- `sin_approx` Approximate sine on the interval from −π to π in single-precision radians. Return `None` outside the finite domain.
- `cos_approx` Approximate cosine on the interval from −π to π in single-precision radians. Return `None` outside the finite domain.
- `exp_approx` Approximate the natural exponential on the finite interval [−80, 80]. Return `None` outside it.
- `log_approx` Approximate natural logarithm for positive finite floats, including subnormals. Other inputs produce `None`.
- `exp2_approx` Approximate two raised to the input when the input times ln(2) is in the domain of `exp_approx`.
- `log2_approx` Approximate base-2 logarithm for positive finite inputs, otherwise return `None`.

## std:libm

- `unsigned` Convert a signed exponent helper value to an unsigned word, falling back to zero on conversion failure.
- `scalbnf` Scale a single-precision value by two raised to a signed integer power. Delay subnormal rounding until the final multiplication.
- `scalbn` Scale a double-precision value by two raised to a signed integer power, including extreme exponents.
- `Reduced32` Hold the high and low parts of a reduced exponential argument and the power-of-two scale in the single-precision path.
- `exp_reduce32` Reduce a single-precision argument by an integer multiple of ln(2), given its magnitude bits and sign.
- `expf` Evaluate the natural exponential using single-precision reduction, polynomial evaluation and scaling.
- `Reduced64` Hold a split reduced argument and scale for the double-precision exponential.
- `exp_reduce64` Reduce a double-precision argument by an integer multiple of ln(2), given the high magnitude word and sign.
- `exp` Evaluate the natural exponential using double-precision reduction, polynomial evaluation and scaling.
- `expf_wide` Widen the input to double precision, evaluate `exp` and round the result to single precision.
- `hypotf` Compute the length of two single-precision components with scaling and a widened sum of squares.

## std:remainder

- `reduce_word` Reduce an unsigned significand by repeated doubling modulo a divisor. Each proper remainder must fit when doubled.
- `f32_remainder` Compute the single-precision remainder for a quotient truncated toward zero. A zero result keeps the dividend’s sign.
- `f64_remainder` Compute the double-precision truncated-quotient remainder, preserving signed zero and returning a canonical NaN for a zero divisor.

## std:trig

- `sine_kernel` Evaluate a reduced angle in double precision and return a single-precision sine.
- `cosine_kernel` Evaluate a reduced angle in double precision and return a single-precision cosine.
- `tangent_kernel` Evaluate tangent for a reduced angle, using a negative reciprocal in an odd quadrant.
- `Power` Track the remaining exponent, current factor and accumulated integer power.
- `two_power` Construct an exact nonnegative integer power of two by repeated squaring.
- `Powers` Accumulate integer powers with the next value for large-angle reduction.
- `Reduction` Pair a quadrant index with a reduced angle in double precision.
- `large_reduction` Reduce a large single-precision angle using integer significands and a fixed 384-bit approximation of 2/π.
- `reduction` Recover the quadrant and residual angle for a finite input, switching to integer reduction for large magnitudes.
- `sinf` Evaluate single-precision sine of an angle in radians using double-precision kernels on the CPU.
- `cosf` Evaluate single-precision cosine of an angle in radians using double-precision kernels on the CPU.
- `tanf` Evaluate single-precision tangent of an angle in radians after quadrant reduction.
- `sincosf` Return a two-component vector containing sine followed by cosine of the same angle in radians.

## std:power

- `Split` Keep high and low parts of a single-precision logarithm for multiplication.
- `high` Clear the low 12 bits of the float representation for a split calculation.
- `signed` Convert a small unsigned helper value through single precision to a signed word. Failed conversion gives zero.
- `unsigned` Convert a small signed helper value through single precision to an unsigned word. Failed conversion gives zero.
- `integer_kind` Classify exponent magnitude bits for the power calculation. Codes 0, 1 and 2 mean noninteger, odd and even.
- `huge_log` Approximate a split base-2 logarithm near one for very large exponents.
- `ordinary_log` Normalize a positive base, including subnormals, to compute its split base-2 logarithm.
- `Normalized` Hold the normalized significand bits, exponent and interval selector for logarithm evaluation.
- `normalized_log` Evaluate the split base-2 logarithm from a prepared significand and exponent.
- `signed_scale` Scale a reduced positive value by a signed power of two, delegating small results to `scalbnf`.
- `exponential_fraction` Evaluate the residual base-2 exponential and apply a supplied integer exponent.
- `exponential` Separate the integer and fractional parts of a split exponent before evaluating a power of two.
- `product` Multiply a split logarithm by the exponent, test overflow and underflow boundaries, then restore the result sign.
- `general` Select the logarithm path for an ordinary positive magnitude or a very large exponent.
- `powf` Raise a single-precision base to a single-precision exponent, including sign and integer-exponent cases for negative bases.

## std:approximation

- `absolute_error` Compute the exact nonnegative distance between two integers.
- `within_absolute` Check whether the integer error fits a nonnegative absolute budget.
- `within_relative` Check a nonnegative rational error budget against the absolute reference value. A zero reference requires equality.
- `probability_at_least` Enumerate an entire nonempty space and compare its success fraction to a valid rational probability. Repeated entries carry repeated weight.

## std:autodiff

- `Term` Multiply one graph wire by a constant coefficient in an affine expression.
- `Binary` Choose addition, subtraction, multiplication or division of two wires.
- `Unary` Choose square root, negation, rectified linear activation or a positive step.
- `Kind` Distinguish constants, scalar operations, affine and gated expressions, selection and indexed reads.
- `Node` Describe one operation with its input wires, constants and operation-specific parameters.
- `base` Create a node with default parameters for the specified operation kind and first two wires.
- `literal` Construct a constant-valued node with no input dependencies.
- `binary` Construct a binary operation on two input wire indices.
- `unary` Construct a unary operation on one input wire index.
- `add_node` Build an addition node for two graph wires.
- `subtract` Build a node that subtracts the second wire from the first.
- `multiply` Build a node for the product of two wires.
- `divide` Build a node for the first wire divided by the second.
- `square_root` Build a square-root node over an input wire.
- `negate` Build a sign-negation node over an input wire.
- `relu` Build a rectified linear node. Reverse evaluation requires a piecewise policy.
- `step` Build a node that gives one for a positive input and zero otherwise. Choose an explicit Boolean gradient policy.
- `linear` Construct an affine expression from weighted wires and a bias.
- `reglu` Multiply an affine expression by a second, rectified affine gate.
- `select` Choose the on wire when the gate is positive and the off wire otherwise. Reverse evaluation follows the selected wire.
- `index_read` Read a table of wires using a wire as index. At each boundary a true flag selects zero and false clamps to the edge.
- `BooleanGradient` Reject step gradients, return zero or use a straight-through estimate.
- `IndexGradient` Reject index gradients, return zero or estimate them with a backward difference.
- `ZeroCotangent` Choose whether reverse evaluation propagates or stops at a zero incoming gradient.
- `Policy` Set the rules for piecewise nodes, Boolean steps, indexing and zero gradients in a reverse pass.
- `smooth` Permit smooth operations and reject piecewise, Boolean and index rules.
- `piecewise` Permit piecewise rules with zero derivatives for steps and indices, propagating zero incoming gradients.
- `sparse_piecewise` Use piecewise rules and skip local reverse work when the incoming gradient is zero.
- `Prepared` Store validated input positions, compacted operations and ordered output roots.
- `Evaluation` Pair forward results with input gradients for a supplied output seed.
- `Forward` Keep the input and intermediate wire values along with the selected outputs.
- `dependencies` Enumerate all wire references in a node, including gates and table entries.
- `moved` Rewrite a node’s wire indices through the position map used during graph compaction.
- `Reachable` Carry live-wire flags and the current wire while traversing a graph backwards.
- `mark` Mark dependencies of a live operation as reachable from the outputs.
- `edges_before` Test that every referenced wire precedes the node about to be added.
- `Validation` Track the next available wire and the graph order check so far.
- `valid_graph` Check width, backward references and output bounds before graph execution.
- `prepare` Check capacity and topology, then remove operations unreachable from the roots. All input positions stay fixed.
- `operation_count` Count retained operation nodes, excluding input wires.
- `input_count` Return the length of the required input vector.
- `output_count` Return the number of ordered output roots and required reverse seeds.
- `affine` Read weighted wires and add them to the bias in term order.
- `read_index` Use a supplied reader to access a table with independent low and high boundary rules. An empty table gives zero.
- `binary_value` Evaluate a chosen arithmetic operation on two scalar values.
- `relu_value` Keep positive values, map nonpositive values to zero and return a canonical NaN for NaN.
- `unary_value` Evaluate a scalar unary operation, using a strict positive test for the step.
- `Observed` Pair a newly computed scalar with the retained wire buffer.
- `ForwardWork` Hold the growing value buffer and a flag tracking finiteness of every index.
- `evaluate_scalar` Read a constant, binary, unary or selection node from the current wire buffer.
- `observe_terms` Compute an affine combination while passing its input buffer through to the caller.
- `evaluate_reglu` Evaluate both affine expressions and multiply the value by its rectified gate.
- `index_position` Map an index to a table position or `None` when the boundary rule selects zero.
- `evaluate_index` Read a table node from the current buffer and return zero for an absent position.
- `forward_step` Evaluate one node, append its value and track invalid indices.
- `forward` Check input length and graph structure, then compute all wire values and outputs. Nonfinite indices give an error.
- `evaluate` Run a forward pass and return just the requested outputs.
- `add` Accumulate a value into the current gradient of one wire.
- `add_terms` Distribute a gradient through an ordered list of weighted terms.
- `Reverse` Carry the gradient buffer and next wire position during reverse traversal.
- `unary_allows` Check whether the policy permits the derivative rule for one unary operation.
- `policy_allows` Test whether a node has an allowed gradient rule for this pass.
- `reverse_reglu` Propagate into the linear terms and, for a positive gate, into the gate terms.
- `reverse_index` Accumulate into the selected table wire and optionally estimate the index derivative by backward difference.
- `reverse_binary` Propagate a scalar gradient to both operands of a binary operation in order.
- `reverse_unary` Apply the unary derivative or the configured step rule to its input.
- `reverse_one` Process one operation in reverse order with the selected zero-gradient policy.
- `accumulate` Validate supplied primal values and seeds by shape, then accumulate over them. Use `vjp` for a fresh forward pass.
- `reverse_values` Apply policy checks and propagate ordered output seeds backwards through an already validated graph.
- `vjp` Run a fresh forward pass and compute its vector–Jacobian product with one seed per output.
- `Loss` Return the mean squared loss, predictions and gradient with respect to inputs.
- `mse` Evaluate a nonempty target of the same length as the output and differentiate the mean squared error. Reject nonfinite loss.

## std:neural

- `Network` Retain a prepared differentiation graph with counts for input features, trainable parameters and output values.
- `Shape` Count parameters and nodes as layers grow, recording the latest width and capacity check.
- `grow` Account for one gated or linear layer and mark the shape invalid if it exceeds capacity.
- `Layer` Accumulate graph nodes and output wires while tracking the next parameter and input count.
- `Dot` Carry product nodes, affine terms and the next parameter index for a weighted sum.
- `dot` Build one weighted sum from input wires, reserving an additional parameter for the bias.
- `hidden_neuron` Append a hidden unit that multiplies one affine expression by a rectified gate.
- `output_neuron` Append a linear output unit with its own weights and bias.
- `hidden_layer` Append a requested number of gated hidden units using the supplied wires.
- `output_layer` Append a requested number of linear output units.
- `network` Prepare a network with gated hidden layers and a linear output layer. Specify a total capacity of at most 1,000,000.
- `parameter_count` Return the weight vector length required by this network, including biases.
- `feature_count` Return the input feature vector length required per prediction.
- `operation_count` Return the number of retained operations in the prepared graph.
- `predict` Evaluate the network after checking the lengths of both the weights and feature vector.
- `mse_gradient` Return mean squared error, predictions and gradients with respect to the weights. Feature gradients are excluded.

## std:learning

- `Adam` Store single-precision weights, moment vectors, step number and decay powers used for bias correction.
- `Config` Choose learning rate, moment decays, epsilon, weight decay and a norm limit for gradients.
- `configuration` Use the given learning rate, decays of 0.9 and 0.999, epsilon of 10⁻⁸, zero weight decay and a unit norm limit.
- `finite` Test whether every element is finite, including the empty list.
- `valid` Check vector lengths, finite weights and moments, nonnegative second moments and bounded decay powers.
- `adam` Initialize zero moments and unit decay powers for finite weights, or report nonfinite input.
- `configuration_valid` Check positive rate and epsilon, decays in [0, 1) and finite nonnegative weight decay and norm limit.
- `abs` Negate negative inputs and preserve either sign of zero.
- `gradient_scale` Compute the multiplier for norm clipping. A zero limit disables clipping.
- `parameter_update` Compute one weight update from its moments, bias corrections, rate and epsilon.
- `update` Validate the optimizer and gradient, apply weight decay and norm clipping, then advance Adam by one step. Invalid or nonfinite updates return an error.

## std:learning_session

- `Overflow` Select whether a full queue rejects the request or records the newest observation as dropped.
- `Settings` Bound the queue and steps per advance, set the publication threshold and choose pause and overflow behavior.
- `Item` Pair an observation with a sequence ID.
- `Session` Track the live and candidate models, observation queue, version, active ticket and progress.
- `Enqueued` Return the new session and whether the observation entered the queue.
- `Order` Track the preceding ID and ordering validity while checking a queue.
- `settings_valid` Require capacity 1 to 4,096, budget 1 to 1,024 and a publication interval between one and capacity.
- `shape` Check session counters, configured bounds, queue order and progress against the active state.
- `create` Initialize both models to the supplied model with an empty queue and next observation ID 1.
- `configure` Replace settings only when the new capacity can hold the whole queue.
- `enqueue` Accept exactly the next ID. Dropping a newest item on overflow advances the ID and records the loss.
- `begin` Start work on a copy of the serving model with a fresh ticket if the session is idle, running and has data.
- `advance_one` Apply one update and validate the candidate. Use `advance` to check the work ticket and budget.
- `advance` Process up to the requested steps on the current ticket, subject to the step budget and remaining queue.
- `publish` Check the ticket, base version, candidate and acceptance rule before replacing the model. A flush can publish a short nonempty batch.
- `cancel` Abandon the current candidate and preserve the queued observations for another attempt.
- `discard` Remove queued observations through a given ID while idle and add them to the drop count.
- `replace_serving` Install a valid model and advance its version. Cancel and restart any active candidate before further work.

## std:policy_gradient

- `Decision` Pair the selected action and probability with the gradient of its log probability.
- `finite` Check that every supplied single-precision value is finite.
- `maximum` Find the largest allowed positive mass, falling back to zero.
- `weights` Validate 1 to 256 nonnegative finite masses and a matching mask. Zero masked entries and scale by the largest permitted mass.
- `probabilities` Normalize the allowed weights to probabilities. A mask without positive allowed mass gives an error.
- `select` Choose a position from accumulated weights using a unit draw. The last positive entry handles boundary rounding.
- `correction` Compute the normalization term in the score from the derivatives of all allowed masses.
- `scores` Subtract the normalization term from the selected mass derivative divided by its mass.
- `decide` Use a supplied draw in [0, 1) to sample an allowed action and return its probability and score after derivative checks.
- `score_action` Score a specified allowed action with positive mass under the current policy without drawing a sample.
- `reinforce` Return the negative score scaled by return minus baseline for a minimizing optimizer.
- `accumulate` Add one decision’s gradient to an equal-length running total and reject nonfinite results.
- `total_gradient` Sum a trajectory’s gradients in decision order, with one return and baseline per decision.
- `mean_gradient` Divide the ordered total gradient by the number of decisions.
- `joint_gradient` Apply a single return and baseline to the sum of conditional scores for an entire sampled computation.
- `returns` Compute discounted returns backwards from a finite bootstrap value, then return them in time order. Discount must be in [0, 1].

## std:search

- `Edge` Connect a prepared JSON parent to a child index and retain the object key.
- `Node` Store a JSON kind tag, exact scalar text and ordered edges for a prepared document.
- `Document` Represent a prepared JSON tree as a list of nodes with a root index.
- `Frequency` Pair an entry name with an observed call count.
- `Candidate` Describe a proposed search step with its source, target, prepared state, default priority and entry counts.
- `node` Read a node by index. An out-of-range index yields a null node with no edges.
- `field` Find the first object edge for a key. Return `None` for the wrong parent kind, a missing key or an invalid index.
- `element` Find an array child by zero-based offset. Return `None` for a non-array, bad offset or invalid index.

## std:objective

- `Cell` Pair a workload name with the observed call count used in a forecast.
- `Candidate` Hold an implementation’s workload, execution and migration forecasts, time horizon and peak storage estimates.
- `Rank` Associate a variant with the lower and upper bounds of its score.
- `rank` Construct a score interval. Call `valid` separately to check the bounds.
- `valid` Require ordered, finite scores within the inclusive range from −10¹⁰⁰ to 10¹⁰⁰.
