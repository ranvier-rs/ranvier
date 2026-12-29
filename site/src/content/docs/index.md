---
title: Ranvier
description: A Rust library for business workflows of several steps
template: splash
hero:
  tagline: Know how far a stopped workflow got, and act on it safely.
  actions:
    - text: Getting started
      link: /start/
      icon: right-arrow
    - text: GitHub
      link: https://github.com/ranvier-rs/ranvier
      icon: external
      variant: minimal
---

Ranvier is a Rust library for business workflows of several steps, such as an order: take it from the stock,
charge the card, hand it to the carrier.

- **It writes down what happened.** Every result is in a journal before the next step begins. If the process
  dies, another one goes on from there.
- **It undoes what was done.** If a later step is refused, the steps before it are undone, the last one first.
- **It does not guess.** If nobody knows whether the card was charged, it is not charged again. The execution
  waits, says which step it is and what can be decided, and goes on when a person has decided.

The journal is in your PostgreSQL. There is no other server to run. A thin HTTP server comes with it, and you
can use another one.

:::caution[Not released yet]
These pages are about 0.60, which is being written. The published release is
[0.59](https://github.com/ranvier-rs/ranvier/tree/v0.59.0), which is a different library in most respects.
:::
