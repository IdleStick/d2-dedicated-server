# ADR 0004: Windows and Linux as First-Class Targets

Status: Accepted

## Decision
The Rust realm/control-plane applications and shared crates target Windows and Linux. Platform-specific process/service/path behavior is isolated behind abstractions. The selected game runtime must be evaluated separately on both platforms.

## Consequences
CI must build/test both operating systems. Documentation must distinguish service platform support from game engine runtime support. Docker is optional, not the only deployment method.
