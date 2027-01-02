# Known bugs

None that was reproduced is open. A bug found in Velocity is listed here with the steps that show
it, where it is in the code, and a way round it, until it is fixed. Numbers are kept: 1 to 11 were
found while building twelve command-line programs with Velocity and in a review of the guides, and
are in the [changelog](../CHANGELOG.md).

There is also [one trap](#a-trap-standard-streams-and-threads) that is not a bug in Velocity, and
[what was noted and not tried again](#noted-earlier-and-not-tried-again).

## A trap: standard streams and threads

A program hangs when `main` keeps `std::io::stderr().lock()` and a binding writes to
`std::io::stderr()` from a thread it started and waits for. The same holds for standard output. This
is how the standard library's locks work and not a bug in Velocity, but it is easy to walk into
where `main` owns the streams and a binding runs its work on another thread. Give the thread a
duplicate of the descriptor: `std::io::stderr().as_fd().try_clone_to_owned()`.

## Noted earlier and not tried again

These are from the review of 2026-12-31 and were not reproduced for this list.

- The tests of the `fetcher` example reach the real crate.
