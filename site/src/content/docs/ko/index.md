---
translates: edef1614346f96d1118a778b352869ab5ada3519
title: Ranvier
description: 여러 단계로 된 업무 워크플로를 위한 Rust 라이브러리
template: splash
hero:
  tagline: 멈춘 워크플로가 어디까지 갔는지 알고, 안전하게 조치합니다.
  actions:
    - text: 시작하기
      link: /ko/start/
      icon: right-arrow
    - text: GitHub
      link: https://github.com/ranvier-rs/ranvier
      icon: external
      variant: minimal
---

Ranvier는 여러 단계로 된 업무 워크플로를 위한 Rust 라이브러리입니다. 주문을 예로 들면 재고에서 꺼내고, 카드로 결제하고,
택배사에 넘기는 일입니다.

- **일어난 일을 적습니다.** 단계의 결과는 다음 단계를 시작하기 전에 저널에 적힙니다. 프로세스가 죽으면 다른 프로세스가
  거기서부터 이어 갑니다.
- **한 일을 되돌립니다.** 뒤의 단계가 거절되면 앞의 단계를 마지막 것부터 되돌립니다.
- **짐작하지 않습니다.** 카드가 결제되었는지 아무도 모르면 다시 결제하지 않습니다. 실행은 멈춰서 어느 단계인지, 무엇을
  정할 수 있는지 알려 주고, 사람이 정하면 이어 갑니다.

저널은 여러분의 PostgreSQL에 있습니다. 따로 돌릴 서버가 없습니다. 얇은 HTTP 서버가 함께 있고, 다른 것을 써도 됩니다.

:::caution[아직 릴리스하지 않았습니다]
이 글은 지금 만들고 있는 0.60을 다룹니다. 게시된 판은
[0.59](https://github.com/ranvier-rs/ranvier/tree/v0.59.0)이며, 대부분의 면에서 다른 라이브러리입니다.
:::
