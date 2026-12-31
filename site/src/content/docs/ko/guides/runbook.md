---
translates: 1d4690e8ffef9c03b0386feec648aa25c6cf5783
title: 운영 런북
description: Ranvier를 쓰는 서비스에 문제가 생겼을 때 무엇을 확인하고 무엇을 할지 단계별로 정리합니다
---

당직 중에 호출된 사람을 위한 문서입니다. 여기 있는 절차는 모두
[small shop 예제](https://github.com/ranvier-rs/ranvier/tree/main/examples/reference)로 직접 해 본 것이며, 이 예제는 Docker로 띄워 연습해 볼
수 있습니다. 명령은 모두 [`ranvier ops`](/ko/guides/terminal/)를 씁니다. 실행 하나, 스케줄, 저장소에 관한 일은 [Studio](/ko/guides/studio/)에서도
할 수 있습니다.

```sh
export RANVIER_INSPECTOR_URL=https://ops.example.com RANVIER_INSPECTOR_TOKEN=…
```

## 증상별 찾기

| 증상 | 볼 곳 |
|---|---|
| `ranvier.execution.held`가 0보다 크거나, 누군가 [알림](/ko/guides/stopped/#알림-받기)을 받음 | [실행이 운영자를 기다릴 때](#실행이-운영자를-기다릴-때) |
| 많은 실행이 같은 이유로 실패함 | [다른 시스템이 멈췄을 때](#다른-시스템이-멈췄을-때) |
| `ranvier.execution.late`가 0보다 크거나, 실행이 `ready`에 머무름 | [실행이 진행되지 않을 때](#실행이-진행되지-않을-때) |
| `/readyz`가 503을 반환함 | [데이터베이스에 연결할 수 없을 때](#데이터베이스에-연결할-수-없을-때) |
| 프로세스가 비정상 종료됨 | [프로세스가 죽었을 때(보통은 할 일 없음)](#프로세스가-죽었을-때) |
| 새 버전에서 문제가 생김 | [롤백하기](#롤백하기) |
| 데이터베이스를 백업에서 복원함 | [백업을 복원한 뒤](#백업을-복원한-뒤) |
| `ranvier ops audit-check`가 1로 끝남 | [감사 로그가 바뀌었을 때](#감사-로그가-바뀌었을-때) |

원인을 찾는 동안 상황이 더 나빠지면 먼저 저장소를 `stopped`로 바꾸세요. 데이터베이스를 끄는 것이 아닙니다. 어느 프로세스에서도 새 단계가
시작되지 않으며, 잃는 것은 없습니다.

```sh
ranvier ops mode stopped --reason 'the bank charges twice'
ranvier ops mode open --reason 'the bank has repaired it'
```

`stopped` 대신 `draining`을 쓰면 이미 진행 중인 실행은 계속하고 새 실행은 받지 않습니다. Studio에서는 두 모드 모두 **Runners** 화면에
있습니다.

## 실행이 운영자를 기다릴 때

1. 실행을 찾고, 왜 멈췄는지 확인합니다.

   ```sh
   ranvier ops list --state held
   ranvier ops show 4f5a8dbe-…
   ```

2. 상대 시스템에 무슨 일이 있었는지 확인합니다. 단계가 보낸 멱등성 키는 `show`에 나옵니다. small shop의 은행이라면 다음과 같습니다.

   ```sh
   curl localhost:3001/payments -H "authorization: Bearer $(cat secrets/bank.token)"
   ```

   짐작으로 정하지 마세요. 오늘 아무도 확인해 줄 수 없다면 실행을 그대로 두세요. 실행은 필요한 만큼 기다립니다.
3. `show`가 출력한 명령 가운데 하나로 결정합니다. 사유를 채우고, `happened`라면 단계가 반환했을 값도 채웁니다.

   | 상대 시스템에서 일어난 일 | 명령 |
   |---|---|
   | 일어났음 | `happened`. 실행이 이어집니다 |
   | 일어나지 않았고, 다시 시도할 만함 | `run-again` |
   | 일어나지 않았고, 다시 시도하지 않음 | `did-not-happen`. 앞 단계들을 되돌립니다 |
   | 직접 바로잡았고, 더 하거나 되돌릴 것이 없음 | `close` |

4. 다른 사람이 승인해야 한다면 그 사람이 실행할 명령이 출력에 나옵니다. 승인하는 사람도 먼저 `show`로 실행을 확인합니다.

각 선택지는 [멈춘 실행 처리하기](/ko/guides/stopped/)에 자세히 나와 있습니다.

## 다른 시스템이 멈췄을 때

`Failure::temporary`를 반환한 단계는 부수 효과를 남기지 않았습니다. 재시도를 다 쓰면 앞 단계들을 되돌리고 실행은 실패로 끝납니다. 따로
바로잡을 것은 없습니다. 아직 필요한 실행만 골라 각각 새 ID로 다시 시작하세요.

```sh
ranvier ops list --state failed --workflow order
ranvier ops show 4f5a8dbe-…
ranvier ops restart 4f5a8dbe-… 0f3c9a57-… --revision 13 --reason 'the bank is back'
```

결과를 기다리는 사람에게 새 ID를 알려 주세요. small shop에서는 고객의 브라우저만 ID를 알고 있으므로 고객이 다시 주문하면 됩니다.

다시 실행해도 안전한 단계가 응답을 받지 못했다면, 실행은 실패하지 않고 보류됩니다. 이때 `run-again`에는 두 번째 사람이 필요 없습니다. 실행이
많으면 `--json` 출력을 이용하세요.

```sh
ranvier ops list --state held --workflow order --limit 100 --json |
  jq -r '.items[] | "\(.id) \(.revision) \(.step)"' |
  while read -r id revision step; do
    ranvier ops run-again "$id" "$step" --revision "$revision" --reason 'the bank is back'
  done
```

이런 일이 잦다면 단계가 더 오래 재시도하게 하세요. [새 버전이 필요 없는](/ko/guides/changing/) 변경입니다.

## 실행이 진행되지 않을 때

1. `ranvier ops store`: 저장소가 `stopped`인지 확인합니다. 그렇다면 누군가 중지한 것이며, 누가 왜 했는지 출력에 나옵니다.
2. `ranvier ops runners`: 살아 있는 러너가 있는지, 마지막으로 확인된 때가 언제인지 봅니다. 러너가 없다면 서비스의 로그를 확인하세요.
3. `ranvier ops check`: 러너들이 지금 있는 실행을 이어 갈 수 있는지 확인합니다. 이어 갈 수 없는 실행마다 이유가 출력됩니다. 보통은 그
   실행을 시작한 워크플로 버전이나 키가 없는 경우이니, 그것이 들어 있는 빌드를 다시 배포하세요.
4. 그 가운데 한 실행에 `ranvier ops show`: `paused`인지, 무언가를 기다리는지 확인합니다. 시그널은 여러분의 서비스가 보내야 합니다.

## 데이터베이스에 연결할 수 없을 때

데이터베이스를 되살리는 것 말고는 할 일이 없습니다. `/readyz`가 503을 반환하므로 이 서비스로 트래픽이 가지 않고, `/livez`는 200을 유지합니다.
프로세스를 재시작하지 마세요. 진행 중이던 단계는 끝까지 실행되고, 결과는 데이터베이스가 응답하면 저장됩니다. 연결이 30초보다 오래 끊겼다면
다른 프로세스가 이 프로세스를 죽은 것으로 판단했을 수 있습니다. 그러면 원래 프로세스가 결과를 저장할 때까지 그 단계는 운영자를 기다립니다.

데이터베이스가 돌아오면 서비스는 몇 초 안에 다시 준비됩니다. 그다음 `ranvier ops list --state held`를 확인하세요.

## 프로세스가 죽었을 때

다른 프로세스가, 또는 재시작한 같은 프로세스가 그 실행들을 이어 갑니다. 다시 실행해도 안전한 단계는 다시 실행되고, 단계의 데이터베이스
트랜잭션은 롤백되었으며, 진행 중이던 나머지 단계는 [운영자를 기다립니다](#실행이-운영자를-기다릴-때). 같은 단계가 프로세스를 세 번 죽였다면,
나머지 실행이 진행될 수 있도록 그 실행을 보류합니다.

## 새 버전을 배포하기 전에

첫 새 프로세스를 시작하기 전에, 새 빌드로 프로덕션 데이터베이스에 대해 다음을 실행합니다.

```sh
ranvier ops plans --json > running.json
my-service plans > new.json
ranvier schematic diff running.json new.json   # 바뀐 내용
my-service check                               # 이어서 진행할 수 없는 실행
```

프로세스가 시작할 때 출력하는 시간(`the end can take this long`)만큼 프로세스에 종료할 시간을 주세요. 새 프로세스에 없는 키도 `check`가
찾아 줍니다.

## 롤백하기

이전 빌드를 배포합니다. 이전 빌드는 새 빌드가 시작한 실행을 건드리지 않으며, `ranvier ops check`가 그 실행들을 보여 줍니다. 이전 코드로
그 실행들을 이어 가도 된다면 `my-service prefer order`로 알려 주세요. 그렇지 않으면 그 실행들은 다음 버전을 기다립니다.
[자세히 보기](/ko/guides/changing/#롤백하기)

## 스케줄 보류하기

```sh
ranvier ops schedules
ranvier ops hold-schedule tidy --reason 'we count by hand tonight'
ranvier ops release-schedule tidy
```

보류는 모든 프로세스에 적용되고, 프로세스를 재시작해도 유지됩니다. 보류하는 동안 예정되어 있던 실행은 나중에 몰아서 실행하지 않습니다.

## 백업을 복원한 뒤

1. 모든 프로세스를 중지하고 데이터베이스를 복원합니다.
2. 프로세스를 하나라도 시작하기 전에 SQL로 저장소를 `stopped`로 바꾸고 스케줄을 보류합니다. 그다음 프로세스를 시작하고, 실행들을 상대
   시스템의 기록과 대조합니다. 쓸 SQL과 확인할 것은 [백업을 복구한 뒤](/ko/guides/changing/#백업을-복구한-뒤)에 있습니다.
3. 저장소를 열고 스케줄을 하나씩 풉니다.

## 키나 토큰이 유출되었을 때

| 유출된 것 | 할 일 |
|---|---|
| 운영자, Studio, 도구의 토큰 | 자격 증명 목록에서 빼고 서비스를 재시작합니다. 그 토큰으로 한 일은 `ranvier ops audit --subject kim`으로 확인합니다 |
| 저널 암호화 키 | [새 키로 바꿉니다](/ko/guides/secrets/#키-교체하기). 이미 기록된 것은 이전 키로 암호화된 채 남으므로 그 실행들을 [되도록 빨리 지웁니다](/ko/guides/database/#오래된-실행-삭제하기) |
| 감사 로그 키 | 새 키로 바꾸고, 이전 키는 검증용으로 남겨 둡니다. 그때부터 그전에 봉인된 기록은 [anchor](/ko/guides/audit/#무결성-검증하기)로만 증명할 수 있습니다 |

## 감사 로그가 바뀌었을 때

`audit-check`가 검증에 실패한 봉인을 보여 줍니다. 데이터베이스에 접근할 수 있는 누군가가 무언가를 고치거나 지운 것입니다. 고쳐야 할 버그가
아니라 보안 사고로 다루세요. 데이터베이스를 지금 상태 그대로 복사해 두고, 누가 쓰기 권한을 가지고 있었는지 확인한 뒤, 가장 최근의
[보관 파일](/ko/guides/audit/#오래된-기록-보관하기)이나 [anchor](/ko/guides/audit/#무결성-검증하기)와 대조하세요.

오랫동안 봉인되지 않은 기록이 있다고 나오면, 봉인하는 프로세스가 실행 중이 아니거나 데이터베이스에 연결하지 못하는 것입니다. 어느 쪽인지는
그 프로세스의 로그에 나옵니다.
