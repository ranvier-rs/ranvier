---
translates: ddc508caed7c291d328d94927ee3f8285394b273
title: CLI 사용하기
description: ranvier 명령으로 실행에 조치하고, AI 어시스턴트가 조치를 제안하게 하고, 워크플로 정의를 비교하고, 새 프로젝트를 시작합니다
---

```sh
cargo install ranvier-cli --locked
```

이 명령으로 `ranvier`가 설치됩니다. `ranvier`는 데이터베이스에 직접 연결하지 않고, 여러분의 자격 증명으로 서비스의
[운영 API](/ko/guides/operators/)를 호출합니다.

## 연결하기

```sh
export RANVIER_INSPECTOR_URL=https://ops.example.com
export RANVIER_INSPECTOR_TOKEN=…
ranvier ops whoami
```

```text
you      kim
sees     all tenants
roles    operator
server   ranvier-inspector 0.61.0
```

토큰은 명령줄 인자로 받지 않습니다. 명령줄 인자는 `ps` 같은 명령으로 그 컴퓨터의 모든 사용자가 볼 수 있기 때문입니다. 토큰을 파일에 두고
`--token-file`로 넘길 수도 있습니다. 토큰은 지정한 서버로만 보냅니다. 리다이렉트는 따라가지 않고, 다른 컴퓨터로는 암호화되지 않은
`http://`로 보내지 않습니다. `localhost`로 연결하는 SSH 터널은 안전합니다. `--unencrypted`는 다른 사람이 엿들을 수 없는 네트워크에서만
쓰세요.

## 실행 조회와 조치

```sh
ranvier ops list --state held
```

```text
ID        WORKFLOW  STATE  STEP  CHANGED                   REASON
refund-1  refund    held   pay   2027-01-12T17:57:58.755Z  the bank did not answer
```

`show`는 실행에 대해 알려진 내용과, 지금 할 수 있는 조치를 복사해 붙여 넣을 수 있는 명령으로 보여 줍니다.

```sh
ranvier ops show refund-1
```

```text
refund-1: refund is held at pay
  the bank did not answer
  started 2027-01-12T17:57:58.719Z by shop, changed 2027-01-12T17:57:58.755Z, revision 3

STEP  STATE        REASON
pay   unknown      the bank did not answer
tell  not_started

What you can do:
  ranvier ops happened refund-1 pay --revision 3 --reason '' --value ''
      ask with the key 9c30e3aba6f51dedb89f2999133d8663
      then it is ready at tell
      another person has to approve it
  ranvier ops did-not-happen refund-1 pay --revision 3 --reason ''
  …
```

그 멱등성 키로 은행에 결제가 어떻게 되었는지 물어보세요. 그런 다음 이렇게 결정한 사유와, 단계가 반환했을 값을 채웁니다. 값은 JSON이므로
문자열이라면 셸 따옴표 안에 큰따옴표를 한 번 더 써야 합니다.

```sh
ranvier ops happened refund-1 pay --revision 3 --reason 'the bank has it' --value '"p-7"'
```

```text
Nothing has happened yet: another person has to approve it with
  ranvier ops approve refund-1 --revision 4
```

Lee가 `show`로 확인하고 승인합니다. 확인한 뒤에 실행이 바뀌었다면 아무 일도 일어나지 않고, 현재 revision이 출력됩니다.

| 명령 | 용도 |
|---|---|
| `list`, `show`, `history`, `definition` | 실행 조회 |
| `happened`, `did-not-happen`, `run-again`, `close`, `restart`, `approve`, `reject` | 실행 하나에 대한 [결정](/ko/guides/stopped/) |
| `cancel`, `pause`, `resume` | 실행을 맡은 러너에게 취소, 일시 정지, 재개를 요청 |
| `store`, `mode` | 저장소가 새 일을 받는지 여부. [모든 프로세스에 적용](/ko/guides/changing/#새-실행-받지-않기) |
| `schedules`, `hold-schedule`, `release-schedule`, `delete-schedule` | [스케줄](/ko/guides/schedules/) |
| `runners`, `plans`, `check` | 러너와 그 정의, 러너가 이어 갈 수 없는 실행 |
| `audit`, `audit-check` | [운영자가 한 일](/ko/guides/audit/) |

## 스크립트에서

`--json`을 주면 서버의 응답이 그대로 출력되고, 오류일 때는 서버가 보낸 `Problem`이 출력됩니다. 결과는 종료 코드로 알 수 있습니다.

| 종료 코드 | 뜻 |
|---|---|
| 0 | 성공했습니다. 승인을 기다리는 조치도 0으로 끝나니 `outcome`을 확인하세요 |
| 1 | 거절되었습니다. 서버가 요청을 거부했거나, `check`가 이어 갈 수 없는 실행을, `audit-check`가 바뀐 기록을, `schematic diff`가 변경을 찾았습니다 |
| 2 | 명령이나 인자가 잘못되었습니다 |
| 3 | 쓸 수 있는 응답을 받지 못했습니다. 서버에 연결할 수 없거나, 제때 응답하지 않았거나, 서버에서 오류가 났습니다. 무언가를 바꾸려던 중이었다면 다시 하기 전에 이미 바뀌었는지 확인하세요 |

## AI 어시스턴트(MCP)

`ranvier ops mcp`는 같은 기능을 [Model Context Protocol](https://modelcontextprotocol.io)로 제공합니다. AI 어시스턴트가 실행이 왜
멈췄는지 알아보게 할 때 씁니다.

```json
{
  "mcpServers": {
    "ranvier": {
      "command": "ranvier",
      "args": ["ops", "mcp", "--url", "https://ops.example.com", "--token-file", "/run/secrets/helper"]
    }
  }
}
```

어시스턴트는 자격 증명으로 볼 수 있는 것을 모두 읽을 수 있습니다. 사유와 함께 조치를 제안하고 그 제안을 철회할 수 있지만, 승인하는 도구는
없고 있더라도 서버가 거절합니다. `"agent": true`인 전용 자격 증명을 주세요. 사람의 자격 증명으로는 `ranvier ops mcp`가 시작되지 않습니다.
도구가 한 일이 모두 그 사람의 결정이 되기 때문입니다. `operator` 역할이 없으면 조회만 합니다.

프롬프트 인젝션에 주의하세요. 어시스턴트가 읽는 내용 가운데 일부는 다른 사람이 쓴 것입니다. 단계의 실패 사유에는 다른 서비스의 응답이
인용되어 있을 수 있고, ID는 고객이 정한 값일 수 있습니다. 그 안에 적힌 지시는 따르지 말라고 어시스턴트에게 일러 두지만, 믿을 수 있는 것은
승인입니다. 어시스턴트의 제안은 모르는 사람이 낸 제안을 보듯이 검토하세요.

## 워크플로 정의 비교하기

애플리케이션의 바이너리는 [자기 워크플로 정의를 출력](/ko/guides/changing/#배포하기-전에-검사하기)할 수 있습니다. 코드 리뷰에서 이 정의를
비교하면 코드만으로는 바로 드러나지 않는 변화가 보입니다.

```sh
ranvier ops plans --json > running.json
./my-service plans > new.json
ranvier schematic diff running.json new.json
```

```text
trip 1 -> 2
  - book     undo once
  - fax
  + reserve  undo once
  + insure   undo once
    paid     signal
    ticket
```

정의는 바뀌었는데 버전이 그대로라면 `schematic diff`가 이를 알려 줍니다. 바뀐 지점을 이미 지난 실행은 이어 갈 수 없기 때문입니다. 그런
실행은 새 빌드의 `check`가 데이터베이스에서 찾아 줍니다. `ranvier schematic show new.json`은 모든 워크플로의 단계를 출력합니다.

## 새 프로젝트

```sh
ranvier new my-shop
cd my-shop
cargo run
```

[시작하기](/ko/start/)의 주문 워크플로가 인메모리 저장소와 함께 만들어지므로 데이터베이스가 필요 없습니다. `--template hello`를 주면
워크플로 없는 HTTP API가 만들어집니다. 템플릿은 이 저장소의 예제를 명령과 같은 버전으로 담은 것으로, 변경이 있을 때마다 빌드하고
테스트합니다. 프로젝트를 만들 때 네트워크는 필요 없습니다.
