---
translates: 2891382a90879e6d4dcf69f342b140daaf2f0fd1
title: 브라우저에서
description: 사람들이 이름과 비밀번호로 로그인하는 Studio로 여러 서비스의 실행을 돌봅니다
sidebar:
  order: 17
---

Studio는 모든 서비스의 실행을 한곳에 보여 주고, 거기에서 정하게 합니다. 로그인한 사람의 이름으로 서비스마다의
[운영 API](/ko/guides/operators/)에 묻습니다. 데이터베이스가 없고, 돌볼 것은 Studio 자신뿐입니다.

| 화면 | |
|---|---|
| Executions | 사람을 기다리는 것, 그다음에 실패한 것. 나머지는 필터로 |
| 실행 하나 | 왜 거기에 있는지, 그림으로 보는 단계, 할 수 있는 일과 그다음에 일어날 일, 일어난 일 전부 |
| Schedules | 다음에 언제 시작하는지, 무엇을 건너뛰었는지. 세우거나 다시 가게 한다 |
| Runners | 누가 어떤 정의로 일하는지, 어느 실행을 이어 갈 수 없는지, 서비스가 새 실행을 받는지 |
| Audit | 사람이 한 일과, log가 적힌 그대로인지 |

## 띄우기

릴리스 전에는 내려받을 image가 없습니다. 만드세요.

```sh
git clone --branch next https://github.com/ranvier-rs/ranvier && cd ranvier
docker build -f studio/Dockerfile -t ranvier-studio .
```

파일 하나, `studio.json`이 필요하고, 그 옆에 거기에서 이름을 댄 token들이 있어야 합니다.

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
docker run --rm -i ranvier-studio hash < password.txt    # 파일에 비밀번호 대신 적을 것
docker run -v ./studio:/etc/ranvier-studio:ro -p 8080:8080 ranvier-studio
```

`hash` 대신 `check`를 주면 파일과 token을 읽고 무엇이 잘못되었는지 말합니다.

- **HTTPS가 필요합니다.** 없으면 브라우저가 session을 지니지 않습니다. 보통은 앞의 proxy가 인증서를 가지고, `trust_proxies`는 그 proxy의
  네트워크입니다. 그래야 Studio가 누가 오는지 압니다. 아니면 Studio에 인증서를 주세요:
  `"tls": { "certificate": "studio.pem", "key": "studio.key" }`. 자기 컴퓨터에서는 `"without_https": true`라고 합니다. 그 host 전체에
  HTTPS가 있으면 proxy가 브라우저에 그렇게 말하게 하세요(`strict-transport-security`). Studio는 그것을 알 수 없습니다.
- **역할 `operator`가 없는 사람은 보기만 합니다.** `tenant`가 있는 사람은 그 tenant의 실행만 봅니다.
- **프로세스 하나입니다.** session은 메모리에 있어서, 다시 띄우면 모두 다시 로그인합니다. 마지막으로 무엇을 한 지 30분, 로그인한 지
  12시간이 지나면 session은 저절로 끝납니다.
- **아무나 닿게 하지 마세요.** 한 주소에서 10번, 또는 한 이름으로 200번 비밀번호가 틀리면 그 주소에서 또는 그 이름으로 길게는 10분 동안
  아무도 들어오지 못합니다. 주소가 많은 사람은 이것으로 누군가를 못 들어오게 할 수 있습니다. 할 수 있다면 여러분의 네트워크에서만 닿게
  하세요. [터미널](/ko/guides/terminal/)은 Studio 없이도 됩니다.
- 파일을 바꾸면 다시 띄웁니다.

## 서비스가 Studio에 주는 것

Studio는 서비스마다 사람을 대신할 수 있는 자격 증명을 가집니다.

```json
{
  "token": "…", "subject": "studio", "all_tenants": true,
  "acts_for": { "all_tenants": true, "roles": ["operator"], "approvals": false }
}
```

그래서 Studio가 어디까지 할 수 있는지는, Studio의 파일이 무엇이라고 하든, 서비스가 정합니다. 어느 tenant까지인지, 어느 역할까지인지입니다.
저널과 감사 log에는 그 사람과, Studio를 거쳐 왔다는 것이 있습니다.

## 두 사람

어떤 결정에는 둘째 사람이 필요합니다. **기본으로는 아무도 Studio에서 승인할 수 없습니다.** Studio에서는 제안하고, 다른 사람이 자기 자격
증명으로 승인합니다. Studio는 거기에 쓸 명령을 제안한 사람에게도 보여 줍니다.

```sh
ranvier ops approve refund-1 --url https://refunds.internal:9090/ --revision 4
```

Studio가 둘 다 할 수 있기 때문입니다. Studio의 host를 차지한 사람은 그 token을 갖고, 그것으로 모든 이름을 갖습니다. 그래도 괜찮다면
`"approvals": true`라고 하세요. 그때부터 두 사람이었다는 것을 지키는 것은 Studio의 로그인뿐이고, 서비스가 뜰 때
[그렇게 말합니다](/ko/guides/production/).
