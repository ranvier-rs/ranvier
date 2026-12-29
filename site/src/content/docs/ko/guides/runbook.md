---
translates: e1b136a7464fe0f7827746fc45c6f1b4b7f7f70b
title: 운영 절차
description: Ranvier를 쓰는 서비스에 문제가 생겼을 때 무엇을 보고 무엇을 할지, 차례대로
sidebar:
  order: 18
---

밤에 불려 온 사람을 위한 글입니다. 여기 있는 것은 모두 [작은 가게](https://github.com/ranvier-rs/ranvier/tree/next/examples/reference)로
해 본 것이고, 가게는 Docker로 띄워 연습할 수 있습니다. 명령은 [`ranvier ops`](/ko/guides/terminal/)의 것입니다. 실행 하나나 일정이나
저장소에 대한 것은 [Studio](/ko/guides/studio/)에서도 할 수 있습니다.

```sh
export RANVIER_INSPECTOR_URL=https://ops.example.com RANVIER_INSPECTOR_TOKEN=…
```

## 어느 것인가

| 보이는 것 | 갈 곳 |
|---|---|
| `ranvier.execution.held`가 0보다 크거나, 누가 [알림을 받았다](/ko/guides/stopped/#알림-받기) | [실행이 사람을 기다린다](#실행이-사람을-기다린다) |
| 많은 실행이 같은 까닭으로 실패했다 | [다른 시스템이 없었다](#다른-시스템이-없었다) |
| `ranvier.execution.late`가 0보다 크거나, 실행이 `ready`에 머문다 | [아무것도 가지 않는다](#아무것도-가지-않는다) |
| `/readyz`가 503으로 답한다 | [데이터베이스가 없다](#데이터베이스가-없다) |
| 프로세스가 죽었다 | [보통은 할 일이 없다](#프로세스가-죽었다) |
| 새 버전이 말썽이다 | [되돌아가기](#되돌아가기) |
| 데이터베이스를 백업에서 되살렸다 | [백업 뒤](#백업-뒤) |
| `ranvier ops audit-check`가 1로 끝난다 | [감사 log가 그대로가 아니다](#감사-log가-그대로가-아니다) |

보는 동안 더 나빠지면 먼저 저장소를 세우세요. 어느 프로세스에서도 단계가 새로 시작하지 않고, 아무것도 잃지 않습니다.

```sh
ranvier ops mode stopped --reason 'the bank charges twice'
ranvier ops mode open --reason 'the bank has repaired it'
```

`stopped` 대신 `draining`은 있는 것은 가게 두고 새 일을 받지 않습니다. Studio에서는 둘 다 Runners 화면에 있습니다.

## 실행이 사람을 기다린다

1. 찾아서 까닭을 봅니다.

   ```sh
   ranvier ops list --state held
   ranvier ops show 4f5a8dbe-…
   ```

2. 무슨 일이 있었는지 상대 시스템에 묻습니다. 단계가 보낸 key가 `show`에 있습니다. 작은 가게의 은행이라면 이렇습니다.

   ```sh
   curl localhost:3001/payments -H "authorization: Bearer $(cat secrets/bank.token)"
   ```

   짐작하지 마세요. 오늘 아무도 말해 줄 수 없으면 그대로 두세요. 실행은 얼마든지 기다립니다.
3. `show`에 있는 명령 가운데 하나로 정합니다. 까닭을 채우고, `happened`라면 단계가 답했을 값도 채웁니다.

   | 그 일이 | |
   |---|---|
   | 일어났다 | `happened`. 실행이 이어 간다 |
   | 일어나지 않았고, 다시 해 볼 만하다 | `run-again` |
   | 일어나지 않았고, 이제 그만한다 | `did-not-happen`. 앞에서 한 일을 되돌린다 |
   | 손으로 바로잡았고, 더 하거나 되돌릴 것이 없다 | `close` |

4. 다른 사람이 승인해야 하면 그 사람이 쓸 명령이 답에 있습니다. 그 사람도 먼저 `show`로 봅니다.

하나하나에 대해서는 [실행이 멈췄을 때](/ko/guides/stopped/)에 더 있습니다.

## 다른 시스템이 없었다

`Failure::temporary`라고 한 단계는 아무 일도 하지 않은 것입니다. 시도를 다 쓰면 앞에서 한 일을 되돌리고 실행은 실패로 끝납니다. 바로잡을
것은 남지 않습니다. 누가 아직 바라는 것만, 하나마다 새 id로 다시 시작하세요.

```sh
ranvier ops list --state failed --workflow order
ranvier ops show 4f5a8dbe-…
ranvier ops restart 4f5a8dbe-… 0f3c9a57-… --revision 13 --reason 'the bank is back'
```

기다리는 사람에게 새 id를 알려 주세요. 작은 가게에서는 고객의 브라우저만 id를 알기 때문에 고객이 다시 주문합니다.

되풀이해도 되는 단계가 답을 받지 못한 것이면 실행은 실패하지 않고 멈춰 있습니다. 그때 `run-again`에는 다른 사람이 필요 없습니다. 많으면
`--json`의 출력을 쓰세요.

```sh
ranvier ops list --state held --workflow order --limit 100 --json |
  jq -r '.items[] | "\(.id) \(.revision) \(.step)"' |
  while read -r id revision step; do
    ranvier ops run-again "$id" "$step" --revision "$revision" --reason 'the bank is back'
  done
```

자주 있는 일이면 단계가 더 오래 시도하게 하세요. [새 버전이 필요 없는](/ko/guides/changing/) 변경입니다.

## 아무것도 가지 않는다

1. `ranvier ops store`: `stopped`인가? 누가 그렇게 한 것이고, 누가 왜 했는지 나옵니다.
2. `ranvier ops runners`: runner가 있고, 마지막으로 언제 보였는가? 없으면 서비스의 log를 봅니다.
3. `ranvier ops check`: runner들이 지금 있는 것을 이어 갈 수 있는가? 이어 갈 수 없는 실행마다 까닭이 나옵니다. 보통은 그 실행을 시작한
   버전이나 열쇠가 없는 것입니다. 그것을 다시 배포하세요.
4. 그 가운데 하나를 `ranvier ops show`로: `paused`인가, 무엇을 기다리는가? 신호는 여러분의 서비스에서 옵니다.

## 데이터베이스가 없다

데이터베이스를 되살리는 것 말고는 할 일이 없습니다. `/readyz`는 503이라서 아무도 그리로 보내지 않고, `/livez`는 200 그대로입니다.
프로세스를 다시 띄우지 마세요. 하던 단계는 끝까지 하고, 결과는 데이터베이스가 답할 때 적습니다. 30초보다 오래 없었으면 다른 프로세스가 이
프로세스를 죽은 것으로 보았을 수 있습니다. 그러면 단계는 자기 프로세스가 결과를 적을 때까지 사람을 기다립니다.

데이터베이스가 돌아오면 서비스는 몇 초 안에 다시 준비됩니다. 그다음에 `ranvier ops list --state held`를 보세요.

## 프로세스가 죽었다

다른 프로세스가, 또는 다시 뜬 같은 프로세스가 그 실행들을 이어 갑니다. 되풀이해도 되는 단계는 다시 하고, 트랜잭션은 취소되었고, 하던
중이던 다른 단계는 [사람을 기다립니다](#실행이-사람을-기다린다). 같은 단계가 프로세스를 세 번 죽였으면, 나머지가 갈 수 있게 그 실행을
멈춰 둡니다.

## 새 버전 전에

첫 새 프로세스를 띄우기 전에, 새 build로, 운영 데이터베이스에 합니다.

```sh
ranvier ops plans --json > running.json
my-service plans > new.json
ranvier schematic diff running.json new.json   # 무엇이 바뀌었는지
my-service check                               # 무엇이 이어 갈 수 없는지
```

프로세스에는 뜰 때 스스로 말하는 만큼(`the end can take this long`) 멈출 시간을 주세요. 새 프로세스에 없는 열쇠도 `check`가 찾습니다.

## 되돌아가기

앞의 build를 띄웁니다. 새 build에서 시작한 것은 건드리지 않고, `ranvier ops check`가 그 목록을 줍니다. 옛 코드로 이어 가도 되면
`my-service prefer order`로 말하세요. 그러지 않으면 그 실행들은 다음 버전을 기다립니다.
[더 읽기](/ko/guides/changing/#되돌아가기)

## 일정이 시작하면 안 된다

```sh
ranvier ops schedules
ranvier ops hold-schedule tidy --reason 'we count by hand tonight'
ranvier ops release-schedule tidy
```

모든 프로세스에서 서 있고, 다시 띄워도 그렇습니다. 그동안의 것은 메우지 않습니다.

## 백업 뒤

1. 모든 프로세스를 멈추고 데이터베이스를 되살립니다.
2. 하나라도 띄우기 전에 SQL로 저장소를 세우고 일정을 세웁니다. 그다음에 띄우고 맞춰 봅니다. SQL과 볼 것은
   [백업을 되살린 뒤](/ko/guides/changing/#백업을-되살린-뒤)에 있습니다.
3. 저장소를 열고 일정을 하나씩 풀어 줍니다.

## 열쇠나 token이 새어 나갔다

| | |
|---|---|
| 운영하는 사람이나 Studio나 도구의 token | 자격 증명에서 빼고 서비스를 다시 띄운다. 그것으로 무엇을 했는지는 `ranvier ops audit --subject kim`이 말한다 |
| 저널의 열쇠 | [새것을 쓴다](/ko/guides/secrets/#새-열쇠). 이미 적힌 것은 옛 열쇠 그대로이니 [되도록 빨리 지운다](/ko/guides/database/#지우기) |
| 감사 log의 열쇠 | 새것을 쓰고, 옛것은 확인할 때를 위해 둔다. 그때부터 그 전에 봉한 것은 [anchor](/ko/guides/audit/#증명)만 증명한다 |

## 감사 log가 그대로가 아니다

`audit-check`가 틀린 봉인을 말합니다. 데이터베이스에 닿을 수 있는 누군가가 고치거나 지운 것입니다. 고칠 결함이 아닙니다. 데이터베이스를
지금 그대로 복사해 두고, 누가 쓸 수 있었는지 보고, 마지막 [보관 파일이나 anchor](/ko/guides/audit/#보관하기)와 맞춰 보세요.

오래 봉하지 않은 기록이 있다고 하면, 봉하는 프로세스가 돌지 않거나 데이터베이스에 닿지 못하는 것입니다. 어느 쪽인지는 그 log에
있습니다.
