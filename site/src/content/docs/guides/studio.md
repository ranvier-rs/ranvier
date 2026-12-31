---
title: Using Studio
description: Manage the executions of several services in a browser with Studio, where operators sign in with a password or their organization's account
---

Studio shows the executions of all your services in one place and lets operators act on them there. It calls each
service's [operations API](/guides/operators/) on behalf of whoever has signed in. It has no database; the only thing
to run is Studio itself.

| Page | Shows |
|---|---|
| Executions | Executions that wait for an operator first, then those that have failed. Others with a filter |
| An execution | Why it stopped where it did, a diagram of its steps, the actions available and what each would lead to, and its full history |
| Schedules | When each schedule runs next, and which runs were skipped. Hold a schedule, or release it |
| Runners | The runners and their definitions, the executions they cannot continue, and whether the service accepts new work |
| Audit | What operators have done, and whether the audit log is unchanged |

## Running Studio

The image is `ghcr.io/ranvier-rs/studio:0.61.0`. It has no shell and does not run as root.
It needs one file, `studio.json`, and the token files that `studio.json` names, in the same folder:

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
docker run --rm -i ghcr.io/ranvier-rs/studio:0.61.0 hash < password.txt    # prints the hash for the file
docker run -v ./studio:/etc/ranvier-studio:ro -p 8080:8080 ghcr.io/ranvier-rs/studio:0.61.0
```

Run `check` instead of `hash` to validate the file and the tokens and see what is wrong with them.

- **Operators need HTTPS.** Without it, a browser does not keep the session cookie. Usually a reverse proxy in front holds
  the certificate, and `trust_proxies` lists its networks, so that Studio knows the client's real address. Or give Studio
  the certificate itself: `"tls": { "certificate": "studio.pem", "key": "studio.key" }`. On your own computer, set
  `"without_https": true`. If every site on that host uses HTTPS, have the proxy tell browsers so
  (`strict-transport-security`): Studio cannot know that.
- **Without the role `operator`, people can only look.** Someone with a `tenant` sees that tenant's executions and no
  others.
- **Studio is a single process.** Sessions are kept in memory, so everyone signs in again after a restart. A session
  expires 30 minutes after the last activity, and 12 hours after signing in.
- **Do not let everyone reach it.** After 10 wrong passwords from one IP address, or 200 for one user name, nobody can
  sign in from that address or with that name for up to 10 minutes. So an attacker with many addresses can lock a
  person out. If you can, let only your own network reach Studio. The [CLI](/guides/terminal/) works without it.
- After changing the file, restart Studio.

## Signing in with your organization's account

If your organization has one account per person for everything, at an OpenID Connect provider such as Keycloak, Entra
ID, Okta, or Google, let operators sign in to Studio with it. Then someone who leaves the organization loses access here
too, and the provider's second factor applies here as well.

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

At the provider, register Studio as a web application that uses the authorization code flow. It has a single redirect
URI: `studio_url` with a `/` at the end, here `https://studio.example.com/`.

- **`people` decides who gets in.** The first entry that matches a person applies, and someone who matches none is
  refused. An entry matches if the claim equals its `value`, or is an array that contains
  it. If your provider has no groups,
  use another claim: `"claim": "email"` for a single person, or for Google `"claim": "hd"` with your domain.
- **`name_claim` is the name recorded in the journals.** Choose a claim that people cannot change themselves. With a new
  name, someone would count as a second person and could approve their own proposals.
- **An email address counts only if the provider has verified it**, which the provider states with the claim
  `email_verified`. Entra ID does not send that claim: use `preferred_username` there. If your provider does not send it
  and you know that nobody there can take someone else's address, set `"trust_email": true`.
- Studio reads claims from the *ID token* only. If the groups are not in it, configure the provider to include them, or
  request the scope it needs: `"scopes": ["groups"]`. When Studio refuses someone, its log lists the claims it received.
- **Someone the provider locks out keeps their session for up to 12 hours,** until it expires. To cut access sooner,
  restart Studio. Signing out of Studio does not sign anyone out of the provider.
- You can keep `operators` alongside the provider, or remove it. An operator with a password can still sign in when the
  provider is down.

## Credentials at each service

Studio has its own credential at each service, which may act for people:

```json
{
  "token": "…", "subject": "studio", "all_tenants": true,
  "acts_for": { "all_tenants": true, "roles": ["operator"], "approvals": false }
}
```

So each service decides how far Studio can reach, whatever `studio.json` says: only these tenants and only these roles.
The journal and the audit log record the person, and that they came through Studio.

## Two-person approval

Some decisions need a second person. **By default, nobody can approve in Studio.** One operator proposes there, and
another approves with their own credential. Studio shows the command for that, also to the operator who proposed:

```sh
ranvier ops approve refund-1 --url https://refunds.internal:9090/ --revision 4
```

The reason is that Studio could otherwise do both: whoever takes over its host gets its token, and with it can act
as any operator. If that risk is acceptable to you, set `"approvals": true` in Studio's credential at the service. From
then on, only Studio's login ensures that two different people agreed, and the service
[reports this](/guides/production/) when it starts.
