#!/bin/sh
exec qemu-system-x86_64 -accel kvm -accel tcg "$@"
