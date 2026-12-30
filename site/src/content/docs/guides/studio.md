---
title: In a browser
description: Look after the executions of several services with Studio, where people log in with a password or the account of their organisation
---

Studio shows the executions of all your services in one place, and lets people decide about them there. It asks the
[operations API](/guides/operators/) of each service, in the name of whoever has logged in. It has no database, and
nothing to operate but itself.

| Page | |
|---|---|
| Executions | Those that wait for a person, then those that have failed. The others with a filter |
| One of them | Why it stands where it does, its steps as a drawing, what can be done and what follows from it, and all that has happened |
| Schedules | When something starts next, and what was skipped. Hold one, or let it go on |
| Runners | Who does the work with which definitions, which executions they cannot go on with, and whether the service takes new ones |
| Audit | What people have done, and whether the log is as it was written |

## Starting it

The image is `ghcr.io/ranvier-rs/studio:0.60.0`. It has no shell and does not run as root.
It needs one file, `studio.json`, and next to it the tokens that it names:

```json
{
  "listen": "0.0.0.0:8080",
  "trust_proxies": ["10.0.0.0/8"],
  "services": [
    { "name": "refunds", "url": "https://refunds.internal:9090", "token_file": "refunds.token" }
  ],
  "operators": [
    { "name": "kim", "password": "$argon2id$…", "roles": ["operator"], "all_tenants": true },
    { "name": "lee", "password": "$argon2id$…", "roles": ["operator"], "tenant": "acme" },
    { "name": "ann", "password": "$argon2id$…", "all_tenants": true }
  ]
}
```

```sh
docker run --rm -i ghcr.io/ranvier-rs/studio:0.60.0 hash < password.txt    # what the file has for a password
docker run -v ./studio:/etc/ranvier-studio:ro -p 8080:8080 ghcr.io/ranvier-rs/studio:0.60.0
```

`check` instead of `hash` reads the file and the tokens, and says what is wrong with them.

- **People need HTTPS.** Without it a browser does not keep the session. A proxy in front has the certificate, and
  `trust_proxies` are its networks, so that Studio knows who comes. Or give Studio the certificate:
  `"tls": { "certificate": "studio.pem", "key": "studio.key" }`. On your own computer say `"without_https": true`. If all of
  that host has HTTPS, let the proxy say so to browsers (`strict-transport-security`): Studio cannot know.
- **Whoever has no role `operator` only looks.** Who has a `tenant` sees its executions and no others.
- **It is one process.** The sessions are in its memory: after a restart people log in again. They end by themselves 30
  minutes after somebody did something last, and 12 hours after they have logged in.
- **Not everybody should reach it.** After 10 wrong passwords from one address, or 200 for one name, nobody gets in from
  there or with that name for up to 10 minutes. So somebody with many addresses can keep a person out. Let only your own
  network reach Studio, if you can. The [terminal](/guides/terminal/) works without it.
- Change the file, and start it anew.

## With the account of the organisation

If your people have one account for everything, at an OpenID provider such as Keycloak, Entra ID, Okta or Google, let
them come in with it. Then a person who leaves is out here too, and a second factor there counts here.

```json
{
  "provider": {
    "title": "Example Corp",
    "issuer": "https://id.example.com/realms/staff",
    "client_id": "ranvier-studio",
    "client_secret_file": "provider.secret",
    "studio_url": "https://studio.example.com",
    "name_claim": "email",
    "people": [
      { "claim": "groups", "value": "operations", "roles": ["operator"], "all_tenants": true },
      { "claim": "groups", "value": "acme-support", "roles": ["operator"], "tenant": "acme" }
    ]
  }
}
```

At the provider, Studio is a web application with the code flow. It gets one address to send people back to, which is
the `studio_url` with a `/` at its end: `https://studio.example.com/`.

- **`people` says who gets in.** The first entry that fits somebody counts, and whoever fits none stays out. A claim is a
  text, or a list with the text in it. For a provider without groups take another one: `"claim": "email"` for one person,
  or for Google `"claim": "hd"` with your domain.
- **`name_claim` is the name in the journals.** Take one that nobody can change for themselves. With a new name
  somebody is a second person, and could approve what they have proposed.
- **An email address counts if the provider has verified it,** which it says with the claim `email_verified`. Entra ID does not
  say it: take `preferred_username` there. If you know that nobody at your provider can have the address of somebody
  else, say `"trust_email": true`.
- Studio reads the claims of the *id token* only. If the groups are not in it, tell the provider to put them there, or
  name the scope that it needs: `"scopes": ["groups"]`. When Studio does not let somebody in, its log says which claims
  there were.
- **Whom the provider locks out stays in for up to 12 hours,** until the session ends. To be faster, start Studio anew.
  Logging out of Studio does not log anybody out of the provider.
- `operators` can stay next to it, or go. One with a password is a way in when the provider is down.

## What a service gives it

Studio has a credential of its own at each service, which may act for people:

```json
{
  "token": "…", "subject": "studio", "all_tenants": true,
  "acts_for": { "all_tenants": true, "roles": ["operator"], "approvals": false }
}
```

So the service decides how far Studio reaches, whatever the file of Studio says: only these tenants, and only these
roles. In the journal and in the audit log there is the person, and that they came by way of Studio.

## Two people

Some decisions need a second person. **By default nobody can approve in Studio.** They propose there, and the other one
approves with a credential of their own. Studio shows the command for it, also to whoever has proposed it:

```sh
ranvier ops approve refund-1 --url https://refunds.internal:9090/ --revision 4
```

The reason is that Studio could do both: whoever takes over its host has its token, and with that every name. If
that is good enough for you, say `"approvals": true`. From then on, the login of Studio is all that makes sure that they
were two people, and the service [says so](/guides/production/) when it starts.
