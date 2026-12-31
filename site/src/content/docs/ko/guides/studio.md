---
translates: ceac88603ed06739fc4c40a22db86fe38f01ffc4
title: Studio 사용하기
description: 비밀번호나 조직 계정으로 로그인하는 Studio에서 여러 서비스의 실행을 브라우저로 관리합니다
---

Studio는 모든 서비스의 실행을 한곳에 보여 주고, 운영자가 그 자리에서 조치하게 해 줍니다. 로그인한 사람을 대신해 각 서비스의
[운영 API](/ko/guides/operators/)를 호출합니다. 데이터베이스가 없으며, 운영할 것은 Studio 자신뿐입니다.

| 화면 | 보여 주는 것 |
|---|---|
| Executions | 운영자를 기다리는 실행을 먼저, 그다음 실패한 실행을 보여 줍니다. 나머지는 필터로 봅니다 |
| 개별 실행 | 지금 위치에서 멈춘 이유, 단계 다이어그램, 할 수 있는 조치와 각 조치의 결과, 지금까지 일어난 일 전부를 보여 줍니다 |
| Schedules | 각 스케줄의 다음 실행 시각과 건너뛴 실행을 보여 줍니다. 스케줄을 보류하거나 풀 수 있습니다 |
| Runners | 러너와 그 정의, 러너가 이어 갈 수 없는 실행, 서비스가 새 일을 받는지를 보여 줍니다 |
| Audit | 운영자가 한 일과, 감사 로그가 바뀌지 않았는지를 보여 줍니다 |

## Studio 실행하기

이미지는 `ghcr.io/ranvier-rs/studio:0.61.0`입니다. 셸이 없고 root로 실행되지 않습니다.
`studio.json` 파일 하나와, 이 파일에 적힌 토큰 파일들이 같은 폴더에 있어야 합니다.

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
docker run --rm -i ghcr.io/ranvier-rs/studio:0.61.0 hash < password.txt    # 파일에 적을 해시를 출력
docker run -v ./studio:/etc/ranvier-studio:ro -p 8080:8080 ghcr.io/ranvier-rs/studio:0.61.0
```

`hash` 대신 `check`를 실행하면 파일과 토큰을 검사해서 무엇이 잘못되었는지 알려 줍니다.

- **운영자에게는 HTTPS가 필요합니다.** HTTPS가 없으면 브라우저가 세션 쿠키를 유지하지 않습니다. 보통은 앞단의 리버스 프록시가 인증서를
  가지고, `trust_proxies`에 그 프록시의 네트워크를 적습니다. 그래야 Studio가 클라이언트의 실제 주소를 알 수 있습니다. 아니면 Studio에
  직접 인증서를 설정하세요: `"tls": { "certificate": "studio.pem", "key": "studio.key" }`. 자기 컴퓨터에서는 `"without_https": true`로
  설정합니다. 그 호스트의 모든 사이트가 HTTPS를 쓴다면 프록시가 브라우저에 그렇게 알리게 하세요(`strict-transport-security`). Studio는 그것을
  알 수 없습니다.
- **`operator` 역할이 없으면 조회만 할 수 있습니다.** `tenant`가 있는 사람은 그 테넌트의 실행만 봅니다.
- **Studio는 프로세스 하나로 동작합니다.** 세션이 메모리에 있으므로 재시작하면 모두 다시 로그인해야 합니다. 세션은 마지막 활동 후 30분,
  로그인 후 12시간이 지나면 만료됩니다.
- **아무나 접근하게 두지 마세요.** 한 IP 주소에서 비밀번호가 10번, 또는 한 사용자 이름으로 200번 틀리면 그 주소나 그 이름으로는 최대
  10분 동안 아무도 로그인할 수 없습니다. 따라서 주소를 많이 가진 공격자는 특정 사람이 로그인하지 못하게 막을 수 있습니다. 가능하다면
  여러분의 네트워크에서만 Studio에 접근하게 하세요. [CLI](/ko/guides/terminal/)는 Studio 없이도 쓸 수 있습니다.
- 파일을 바꾼 뒤에는 Studio를 재시작하세요.

## 조직 계정으로 로그인하기

조직에서 Keycloak, Entra ID, Okta, Google 같은 OpenID Connect 공급자의 계정 하나로 모든 곳에 로그인한다면, Studio에도 그 계정으로
로그인하게 하세요. 그러면 조직을 떠난 사람은 Studio에서도 접근 권한을 잃고, 공급자의 2단계 인증이 Studio에도 그대로 적용됩니다.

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

공급자에는 Studio를 authorization code 흐름을 쓰는 웹 애플리케이션으로 등록합니다. 리다이렉트 URI는 하나이며, `studio_url` 끝에 `/`를
붙인 값입니다. 여기서는 `https://studio.example.com/`입니다.

- **누가 들어올 수 있는지는 `people`이 정합니다.** 그 사람에게 처음으로 맞는 항목이 적용되고, 맞는 항목이 없으면 로그인이 거부됩니다. 클레임이
  항목의 `value`와 같거나, 그 값을 담은 배열이면 맞는 것으로 봅니다. 공급자에 그룹이 없다면 다른 클레임을 쓰세요. 한 사람만 허용할 때는
  `"claim": "email"`을, Google이라면 도메인을 적은 `"claim": "hd"`를 씁니다.
- **`name_claim`은 저널에 기록되는 이름입니다.** 본인이 바꿀 수 없는 클레임을 고르세요. 이름을 바꿀 수 있으면 같은 사람이 다른 사람으로
  인식되어 자기 제안을 스스로 승인할 수 있습니다.
- **이메일 주소는 공급자가 확인한 경우에만 인정됩니다.** 공급자는 `email_verified` 클레임으로 이를 알립니다. Entra ID는 이 클레임을 보내지
  않으므로 `preferred_username`을 쓰세요. 공급자가 이 클레임을 보내지 않고, 그 공급자에서는 아무도 남의 주소를 쓸 수 없다는 것을 안다면
  `"trust_email": true`로 설정합니다.
- Studio는 *ID 토큰*의 클레임만 읽습니다. 그룹이 ID 토큰에 없다면 공급자가 넣게 설정하거나, 필요한 스코프를 요청하세요:
  `"scopes": ["groups"]`. Studio가 누군가의 로그인을 거부하면 받은 클레임 목록이 로그에 남습니다.
- **공급자가 막은 사람도 최대 12시간 동안 세션이 유지됩니다.** 세션이 만료될 때까지입니다. 더 빨리 막아야 한다면 Studio를 재시작하세요.
  Studio에서 로그아웃해도 공급자에서는 로그아웃되지 않습니다.
- `operators`는 공급자와 함께 남겨 두어도 되고 지워도 됩니다. 비밀번호가 있는 운영자는 공급자가 멈추었을 때도 로그인할 수 있습니다.

## 서비스의 자격 증명

Studio는 서비스마다 사람을 대신할 수 있는 자기 자격 증명을 가집니다.

```json
{
  "token": "…", "subject": "studio", "all_tenants": true,
  "acts_for": { "all_tenants": true, "roles": ["operator"], "approvals": false }
}
```

따라서 `studio.json`에 무엇이 적혀 있든, Studio가 어디까지 접근할 수 있는지는 각 서비스가 정합니다. 여기에 적힌 테넌트와 역할까지만
허용됩니다. 저널과 감사 로그에는 그 사람과, Studio를 거쳐 왔다는 사실이 기록됩니다.

## 2인 승인

어떤 결정에는 두 번째 사람이 필요합니다. **기본 설정에서는 아무도 Studio에서 승인할 수 없습니다.** 한 운영자가 Studio에서 제안하면, 다른
운영자가 자기 자격 증명으로 승인합니다. Studio는 승인에 쓸 명령을 보여 주며, 제안한 운영자에게도 보여 줍니다.

```sh
ranvier ops approve refund-1 --url https://refunds.internal:9090/ --revision 4
```

기본으로 막아 두는 이유는, 그러지 않으면 Studio 혼자 제안과 승인을 모두 할 수 있기 때문입니다. Studio의 호스트를 장악한 사람은 Studio의 토큰을 얻고, 그것으로 어느
운영자로든 행세할 수 있습니다. 이 위험을 받아들일 수 있다면 서비스에 있는 Studio의 자격 증명에 `"approvals": true`를 설정하세요. 그때부터는
서로 다른 두 사람이 동의했다는 것을 Studio의 로그인만이 보장하며, 서비스가 시작될 때 [이를 보고합니다](/ko/guides/production/).
