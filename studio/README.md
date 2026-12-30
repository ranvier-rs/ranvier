# Ranvier Studio

People look after the executions of several services in a browser: see where they stand, say what happened, approve
what somebody else has proposed, hold a schedule, and look up who has done what.

It is a Ranvier application itself (`ranvier-http`), and asks the `ranvier-inspector` of each service in the name of
whoever has logged in. It has no database. The guide is
[In a browser](https://ranvier.studio/guides/studio/), and what it promises is in
[`docs/spec/studio.md`](../docs/spec/studio.md).

To try it out without a service of your own, see [`examples/service/main.rs`](examples/service/main.rs). The image:

```sh
docker build -f studio/Dockerfile -t ranvier-studio .
```
