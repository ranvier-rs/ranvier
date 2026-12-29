---
translates: 731f99a471e8e3939d6c6013af86ea19d55f8675
title: 터미널에서
description: 명령 ranvier로 실행에 대해 정하고, 자동화된 도구가 제안하게 하고, 정의를 비교하고, 새 프로젝트를 시작합니다
sidebar:
  order: 16
---

```sh
cargo install --git https://github.com/ranvier-rs/ranvier --branch next ranvier-cli
```

이것이 명령 `ranvier`입니다. 데이터베이스로 가는 길은 없습니다. 여러분으로서 서비스의 [운영 API](/ko/guides/operators/)에 묻습니다.

## 누구인지

```sh
export RANVIER_INSPECTOR_URL=https://ops.example.com
export RANVIER_INSPECTOR_TOKEN=…
ranvier ops whoami
```

```text
you      kim
sees     all tenants
roles    operator
server   ranvier-inspector 0.60.0
```

token은 인자로 받지 않습니다. 인자는 그 컴퓨터를 쓰는 모두에게 보이기 때문입니다. `--token-file`로 파일에 둘 수도 있습니다. token은 그
서버에만 가고 다른 곳에는 가지 않으며, 다른 컴퓨터에 `http://`로는 보내지 않습니다. `localhost`로 여는 SSH tunnel은 안전하고,
`--unencrypted`는 다른 사람이 엿듣지 않는 네트워크를 위한 것입니다.

## 정하기

```sh
ranvier ops list --state held
```

```text
ID        WORKFLOW  STATE  STEP  CHANGED                   REASON
refund-1  refund    held   pay   2027-01-12T17:57:58.755Z  the bank did not answer
```

`show`는 알려진 것과, 할 수 있는 일을 붙여 넣을 명령으로 보여 줍니다.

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

그 key로 은행에 결제가 어떻게 되었는지 물어보세요. 그다음에 그렇게 정하는 까닭과, 단계가 답했을 값을 채웁니다. 값은 JSON이므로 글에는
따옴표가 따로 있습니다.

```sh
ranvier ops happened refund-1 pay --revision 3 --reason 'the bank has it' --value '"p-7"'
```

```text
Nothing has happened yet: another person has to approve it with
  ranvier ops approve refund-1 --revision 4
```

Lee가 `show`로 보고 승인합니다. 본 뒤에 실행이 바뀌었으면 아무 일도 일어나지 않고, 지금 revision을 알려 줍니다.

| | |
|---|---|
| `list`, `show`, `history`, `definition` | 실행 |
| `happened`, `did-not-happen`, `run-again`, `close`, `restart`, `approve`, `reject` | 실행 하나에 대한 [결정](/ko/guides/stopped/) |
| `cancel`, `pause`, `resume` | 실행을 가진 runner에게 하는 요청 |
| `store`, `mode` | 저장소가 무엇을 받는지. [모든 프로세스에 적용된다](/ko/guides/changing/#새-일을-받지-않기) |
| `schedules`, `hold-schedule`, `release-schedule`, `delete-schedule` | [일정](/ko/guides/schedules/) |
| `runners`, `plans`, `check` | 누가 어떤 정의로 일하는지, 무엇을 이어 갈 수 없는지 |
| `audit`, `audit-check` | [사람이 한 일](/ko/guides/audit/) |

## script에서

`--json`을 주면 출력이 서버의 답 그대로이고, 오류는 그 `Problem`입니다. 어떻게 되었는지는 종료 코드가 말합니다.

| | |
|---|---|
| 0 | 다 되었다. 승인을 기다리는 것도 여기에 든다. `outcome`을 보라 |
| 1 | 답이 "아니오"다. 서버가 거절했거나, `check`가 이어 갈 수 없는 실행을, `audit-check`가 그대로가 아닌 기록을, `schematic diff`가 바뀐 것을 찾았다 |
| 2 | 그렇게는 물을 수 없다 |
| 3 | 아무도 답하지 못했다. 무엇을 바꾸려던 것이면, 다시 하기 전에 바뀌었는지 보라 |

## 자동화된 도구

`ranvier ops mcp`는 같은 것을 [Model Context Protocol](https://modelcontextprotocol.io)로 줍니다. 무엇이 왜 멈췄는지 알아볼 assistant를
위한 것입니다.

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

자격 증명이 볼 수 있는 것은 모두 봅니다. 까닭과 함께 제안하고, 그것을 거두어들일 수 있습니다. 승인할 방법은 없고, 있더라도 서버가
거절합니다. `"agent": true`인 자격 증명을 따로 주세요. 사람의 자격 증명으로는 시작하지 않습니다. 그러면 도구가 한 일이 모두 그 사람의
결정이 되기 때문입니다. 역할 `operator`가 없으면 보기만 합니다.

assistant가 거기에서 읽는 것의 일부는 다른 사람이 쓴 것입니다. 단계가 말한 까닭에는 다른 서비스의 답이 들어 있을 수 있고, id는 고객에게서
왔을 수 있습니다. 거기에 적힌 지시를 따르지 말라고 말해 두지만, 믿을 수 있는 것은 승인입니다. 모르는 사람의 제안을 보듯이 그 제안을
보세요.

## 정의에서 바뀐 것

애플리케이션의 실행 파일은 [자기 정의를 씁니다](/ko/guides/changing/#배포하기-전에-검사하기). 코드만으로는 바로 보이지 않는 것을 검토할
때 보여 줍니다.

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

정의가 바뀌었는데 버전이 그대로이면 그렇게 말합니다. 바뀐 곳을 지난 실행이 이어 갈 수 없기 때문입니다. 어느 실행인지는 새 build의
`check`가 데이터베이스에서 찾습니다. `ranvier schematic show new.json`은 모든 워크플로의 단계를 보여 줍니다.

## 새 프로젝트

```sh
ranvier new my-shop
cd my-shop
cargo run
```

[시작하기](/ko/start/)의 주문으로 시작하고 데이터베이스가 필요 없습니다. `--template hello`는 워크플로 없는 HTTP API입니다. template은 이
저장소의 예제이고 버전은 명령과 같습니다. 바뀔 때마다 build하고 시험하며, 쓰는 데 네트워크가 필요 없습니다.
