<div align="center">

[English](README.md) | [한국어](README.ko.md) | [日本語](README.ja.md)

  <img src="public/icon.png" alt="KeyGlow 아이콘" width="112" />

# KeyGlow

### 키보드를 보고, 모든 키를 제어하세요.

Windows용 경량·로컬 우선 비주얼 키보드 컨트롤러입니다.

화면 속 키보드에서 원하는 키를 클릭해 비활성화하고, 다시 클릭하면 즉시 활성화할 수 있습니다. KeyGlow는 단순히 UI 상태만 바꾸는 것이 아니라 Windows 입력 레벨에서 실제 키 입력을 제어합니다.

[![Windows 10/11](https://img.shields.io/badge/Windows-10%20%7C%2011-0078D4?logo=windows11&logoColor=white)](#지원-플랫폼)
[![Tauri 2](https://img.shields.io/badge/Tauri-2-24C8DB?logo=tauri&logoColor=white)](https://tauri.app/)
[![Rust](https://img.shields.io/badge/Rust-native%20input-000000?logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![React](https://img.shields.io/badge/React-19-61DAFB?logo=react&logoColor=111)](https://react.dev/)
[![Local First](https://img.shields.io/badge/privacy-local--first-B6F25C)](#프라이버시)

[웹사이트](https://keyglow.trenchclub.dev/) · [X @0xSAPGUN](https://x.com/0xSAPGUN) · [GitHub](https://github.com/sapgun/KeyGlow)

> **상태:** v0.1.0, 프리릴리스입니다. 아직 공개 릴리스는 발행되지 않았으니 소스에서 빌드하거나 CI 아티팩트를 사용하세요. 실기기 물리 키 검증은 진행 중입니다.

</div>

---

## 왜 KeyGlow인가요?

대부분의 키보드 설정 프로그램은 특정 제조사 하드웨어에 종속되어 있습니다. KeyGlow는 Logitech, Razer, Keychron, Leopold, Akko 등 특정 브랜드와 무관하게 동작하는 범용 비주얼 컨트롤러를 지향합니다.

사용 중인 실제 키보드와 가장 가까운 키보드 종류를 고른 뒤, 화면에서 원하는 키를 직접 제어하면 됩니다.

- 키 클릭 → 비활성화
- 다시 클릭 → 활성화
- 실제 키 입력 → 화면에서 실시간 점등
- 재시작 없이 키보드 종류 전환
- 작업용 / 게임용 / 사용자 정의 프로필 저장
- 계정, 텔레메트리, 클라우드 없이 로컬에서 동작

> KeyGlow는 키보드 모양만 보여주는 목업이 아닙니다. 비활성화된 키는 Windows 저수준 키보드 훅에서 실제로 차단됩니다.

## 인터페이스

KeyGlow의 핵심 상태 표현은 단순합니다.

| 상태 | 의미 |
| --- | --- |
| 🟢 형광 점등 | 활성화된 키 |
| ✨ 강한 점등 / 눌림 | 현재 실제로 누르고 있는 키 |
| ⚫ 어두움 | 비활성화된 키 |

### 스크린샷

<p align="center">
  <img src="docs/assets/keyglow-gui-2026-12-30.jpg" alt="고정 키보드 무대, 상단 상태 바, 설정 드로어가 열린 KeyGlow 메인 화면" width="100%" />
</p>

## 주요 기능

### 키별 비주얼 제어

고정된 키보드 무대에서 키를 클릭하면 현재 프로필에서 그 키가 어떻게 동작하는지 인스펙터에 표시되고, 켜기/끄기, 리매핑, 매크로 걸기를 바로 할 수 있습니다. 상단 상태 바에는 활성 프로필이 왜 선택됐는지(수동 고정, 앱 규칙 일치, 기본값)가 항상 표시됩니다. 첫 실행에는 목적 카드(실수 키 끄기, 대표 리매핑, 고양이 잠금, QMK/VIA 가져오기)와 신뢰 배너가 나오고, 간편/목록 보기 토글로 모든 규칙 패널에 한 번에 닿을 수 있으며, 레이아웃·기기·긴급 단축키는 설정 드로어에 있습니다.

**Ctrl+K**로 변경을 요청할 수 있습니다. 프리셋을 고르거나 직접 만들면 시뮬레이션 Diff가 표시되고(바뀌는 키는 무대에서 노랗게 빛납니다), 확인 후 적용하거나 취소합니다. 적용한 변경은 되돌릴 수 있습니다. 에이전트 CLI와 같은 검증된 plan 서비스를 쓰며, 긴급 해제 변경 요청은 물리 키 전용 정책으로 거부됩니다.

### 실시간 키 점등

실제 키보드의 key-down / key-up 이벤트가 UI에 반영되어 가상 키보드가 실시간 컨트롤 서피스처럼 동작합니다.

### 다양한 키보드 종류

KeyGlow는 물리적인 키보드 종류와 동작 프로필을 별개로 관리합니다.

| 키보드 종류 | 설명 |
| --- | --- |
| 데스크톱 키보드 | 숫자패드가 있는 일반 PC 키보드 |
| 슬림 데스크톱 | 숫자패드만 없는 일반 데스크톱 키보드 |
| 컴팩트 키보드 | 방향키와 F키가 있는 작은 배열 |
| 미니 키보드 | 방향키는 있고 별도 F키 줄은 없는 작은 배열 |
| 노트북형 키보드 | 방향키와 F키 줄이 없는 가장 작은 배열 |
| 풀사이즈 ISO 키보드 | 105키, Left Shift 옆 추가 키와 tall Enter 포함 |
| 풀사이즈 JIS 키보드 | 109키, 변환·무변환·가나 키 포함 |
| HHKB 스타일 키보드 | 60키, Caps 자리에 Control, Enter 위 Delete |
| Alice 스타일 키보드 | 66키, B 키 2개와 스페이스바 2개의 스플릿 인체공학 배열 |
| 스플릿 키보드 | 76키, 엄지 클러스터가 있는 좌우 분리형 |

사용자 화면에서는 TKL, 75%, 65%, 60% 같은 매니아 중심의 비율 표기보다 실제 형태를 바로 이해할 수 있는 키보드 종류 이름을 사용합니다.

내부적으로는 `fullsize-ansi`, `tkl-ansi`, `75-ansi`, `65-ansi`, `60-ansi` 같은 데이터 기반 레이아웃 정의를 그대로 사용하므로, 렌더러를 다시 만들지 않고 새로운 키보드 종류를 추가할 수 있습니다. HHKB, Alice, 스플릿 레이아웃은 레이아웃 팩(`hhkb`, `alice`, `split`)으로 제공되며 `registerLayoutPack`으로 등록됩니다.

커스텀 레이아웃은 검증된 JSON 파일(최대 64 KiB, 120키)로 가져와 적용 전에 미리볼 수 있습니다. 가져온 레이아웃은 목록에 "가져옴"으로 표시됩니다.

### 프로필

상황별로 다른 키 상태를 저장할 수 있습니다.

- Default
- Gaming
- Coding
- 사용자 정의 프로필

프로필 생성, 복제, 이름 변경, 초기화, 삭제 및 재시작 후 복원이 가능합니다.

### 앱별 프로필

전경 앱이 바뀌면 프로필이 자동으로 전환됩니다. 앱 실행 파일을 프로필에 연결하는 규칙을 추가하면, 전경 앱을 50ms마다 확인하고 200ms 디바운스 후 전환합니다. 규칙은 창 제목이 아니라 실행 파일 경로로 매칭합니다.

우선순위: Cat Lock > 긴급 해제 후 일시중지 > 수동 선택 > 앱 규칙 > Default. 수동 선택은 전경 앱이 바뀌어도 유지되며, 자동 전환으로 돌아가려면 "자동 전환 재개"를 사용합니다. 전환 시 `settings.json`은 쓰지 않습니다. 저장되는 프로필은 직접 선택한 프로필 그대로입니다.

### 키 리매핑

프로필별로 키 하나를 다른 키로 바꿉니다. 교체된 키는 사용자 모드에서 `SendInput`으로 주입합니다. 드라이버, 관리자 권한, 레지스트리 변경은 필요 없습니다. 주입된 키는 다시 리매핑되지 않아 순환이 생기지 않으며, 주입에 실패하면 원래 물리 키를 그대로 전달합니다. 긴급 단축키와 Cat Lock은 리매핑보다 항상 우선합니다.

### 매크로와 레이어

매크로는 키 down/up 스텝과 각 스텝 전 대기 시간으로 구성합니다. 프로필당 최대 16개, 매크로당 최대 64스텝, 스텝당 5000ms, 1회 실행 30000ms까지 가능합니다. 실행 중 트리거를 다시 눌러도 무시되고, 다른 키는 계속 동작합니다. Esc(또는 지정한 취소 키)를 누르면 실행이 즉시 중단되고 눌려 있던 스텝 키가 해제됩니다.

레이어는 활성화된 동안 기본 키맵을 교체합니다. 전환 키는 hold 모드(누르고 있는 동안 활성화) 또는 toggle 모드(누를 때마다 전환)로 동작하며, 전환 키 자체는 소비됩니다.

### QMK / VIA 가져오기·내보내기

QMK `keymap.json`이나 VIA JSON 파일을 프로필로 가져올 수 있습니다(기본 키맵과 레이어, 매크로는 가져오지 않음). 프로필을 다시 내보낼 수도 있습니다. 키보드에 펌웨어를 플래싱하는 것은 범위 밖입니다. KeyGlow는 Windows에서 키를 제어하는 앱이지 펌웨어 도구가 아닙니다.

### 🐈 Cat Lock

고양이, 아이, 청소용 천 등이 키보드 위에 올라왔을 때 모든 키를 즉시 차단하는 기능입니다.

Cat 버튼 또는 긴급 단축키(설정 가능, 기본값 `Ctrl + Shift + F12`)로 해제할 수 있습니다.

<p align="center">
  <img src="docs/assets/keyglow-cat-lock.jpg" alt="빛나는 키보드 위에 앉은 고양이 — Cat Lock이 발 입력으로부터 지켜줍니다" width="100%" />
</p>

### 긴급 해제

`Ctrl + Shift + F12`는 일반 프로필에서 비활성화할 수 없습니다. 실행 즉시 모든 키를 다시 활성화하고 Default 프로필로 돌아갑니다.

단축키는 설정에서 변경할 수 있습니다. Ctrl / Shift / Alt 중 2개 이상과 메인 키를 선택하세요(예: F12가 동작하지 않는 키보드라면 `Ctrl + Shift + U`). `Ctrl + Shift + F12`는 항상 백업으로 유지됩니다.

### 시스템 트레이

메인 창을 닫으면 KeyGlow는 트레이로 숨겨집니다. 트레이 메뉴에서 완전히 종료하면 키보드 훅이 해제되고 정상 입력 상태로 복원됩니다.

### 다국어 UI

현재 지원 언어:

- English
- 한국어
- 日本語

### 연결된 키보드 (관찰 전용)

설정 드로어에 연결된 키보드 목록(인터페이스 경로, VID/PID, Windows가 제공하는 경우 친화 이름)이 표시되고, 입력이 어느 키보드에서 왔는지 보여주며 핫플러그 시 갱신됩니다. 관찰 전용입니다. 드라이버 없이는 기기별 차단이 불가능하므로 약속하지 않습니다. 훅이 삼킨 키는 `WM_INPUT`이 오지 않을 수 있어 필터링 중에는 관찰이 끊길 수 있습니다. 시스템/팬텀 항목은 키보드 개수에서 제외하고 접어 표시합니다.

### 에이전트 CLI

`keyglow-cli.exe`로 AI 에이전트나 스크립트가 GUI를 누르지 않고
KeyGlow 상태를 읽고, 검증된 변경을 적용할 수 있습니다. `status`,
`devices`, `doctor`, `watch`(NDJSON 상태 메타 이벤트), `schema`,
`capabilities` 읽기와, plan 기반 쓰기(`plan preview` 드라이런
diff, revision 충돌 검사와 멱등성 키를 갖춘 `plan apply`, change
id로 `undo`), `profile activate`(pinned/auto), `profile
resume-auto`, `cat-lock enable`(선택적 TTL)을 제공합니다. 모든
쓰기는 변경 영수증을 반환합니다. 실행 중인 앱과는 로컬 named
pipe로 통신합니다(소유자 전용 DACL, 네트워크 없음). 설계상 긴급
해제, Cat Lock 해제, 안전 epoch 초기화, 키 주입 명령은 없고,
plan으로 긴급 해제 키를 끄거나 리매핑할 수도 없으며, 키 입력
데이터도 노출되지 않습니다. 실기기에서의 파이프 동작은 아직
검증 중입니다(Test 27–28).
자세한 내용: [docs/AGENT-NATIVE.md](docs/AGENT-NATIVE.md).
에이전트용 스킬 패키지는 [skills/keyglow](skills/keyglow/SKILL.md),
공개 JSON 스키마는 [docs/schema](docs/schema/protocol.schema.json)에
있습니다.

```text
keyglow-cli status --json
keyglow-cli doctor
keyglow-cli plan preview --file plan.json --json
keyglow-cli plan apply --plan-id ID --expected-revision N --json
keyglow-cli undo --change-id ID
keyglow-cli profile activate gaming --pinned
keyglow-cli cat-lock enable --ttl 600
```

먼저 preview로 diff를 확인하고, preview의 revision으로 apply합니다.
`conflict`가 나오면 상태가 움직인 것이니 강제하지 말고 다시
preview하세요. 종료 코드: 0 성공, 2 검증/충돌, 3 경계 거부,
4 앱 미실행.

## 동작 방식

```text
물리 키보드
     ↓
WH_KEYBOARD_LL  (SetWindowsHookExW)
     ↓
KeyGlow FilterEngine
     ↓
 비활성화 상태인가?
    /       \
   예       아니오
   ↓          ↓
이벤트 차단   CallNextHookEx
               ↓
          Windows 앱
```

키보드 훅 콜백은 의도적으로 최소한의 작업만 수행합니다.

- 디스크 I/O 없음
- 네트워크 요청 없음
- 입력 키 로그 저장 없음
- 훅 내부에서 React 작업 없음
- 저비용 인메모리 상태 조회 및 이벤트 전달만 수행

UI 업데이트는 비동기로 전달해 키보드 필터링 지연을 최소화합니다.

## 지원 플랫폼

| 플랫폼 | 상태 |
| --- | --- |
| Windows 11 | ✅ 지원 |
| Windows 10 | ✅ 지원 |
| macOS | ⏳ 미지원 |
| Linux | ⏳ 미지원 |

Windows 전용 입력 코드는 네이티브 플랫폼 레이어에 분리되어 있어 향후 다른 OS 지원을 확장할 수 있습니다.

## 빠른 시작

### 요구 사항

- Node.js 20+
- Rust stable 1.77+
- WebView2
- MSVC C++ toolchain이 포함된 Visual Studio Build Tools

### 개발 실행

```bash
git clone https://github.com/sapgun/KeyGlow.git
cd KeyGlow
npm install
npm run tauri dev
```

레이아웃 생성기 수정 후 JSON 재생성:

```bash
npm run gen:layouts
```

전체 테스트:

```bash
npm run test:all
```

## Windows 빌드

```bash
npm run tauri build
```

예상 출력:

```text
src-tauri/target/release/bundle/nsis/KeyGlow_0.1.0_x64-setup.exe
release/KeyGlow_0.1.0_x64-setup.exe

src-tauri/target/release/keyglow.exe
release/KeyGlow.exe
```

현재 설치 프로그램은 사용자 단위 설치를 사용하며 일반적인 사용에는 관리자 권한이 필요하지 않습니다.

## 프라이버시

KeyGlow는 로컬 우선으로 설계되었습니다.

- 텔레메트리 없음
- 분석 기능 없음
- 클라우드 계정 없음
- 네트워크 연결 불필요
- 입력한 키 기록을 디스크에 저장하지 않음
- 레지스트리를 이용한 영구 키 차단 없음

실시간 key-down/up 이벤트는 로컬 UI에서 키캡을 점등하기 위한 용도로만 사용됩니다.

설정은 일반적으로 다음 위치에 저장됩니다.

```text
%APPDATA%\com.keyglow.app\settings.json
```

## 안전 및 제한사항

KeyGlow는 일반 사용자 모드에서만 동작하도록 설계했습니다.

- 현재 필터링은 개별 물리 키보드가 아니라 Windows 세션 전체에 적용됩니다.
- 키 리매핑, 매크로, 레이어는 `SendInput`으로 키를 주입합니다(사용자 모드, 드라이버 없음). 주입된 키는 관리자 권한 앱에 도달하지 못할 수 있으며(UIPI), 다시 리매핑되거나 긴급 단축키 카운트에 포함되지 않습니다.
- `Ctrl + Alt + Delete`와 Secure Attention Sequence는 Windows가 보호합니다.
- 대부분의 키보드에서 `Fn` 키는 펌웨어가 처리하므로 일반 Windows 키처럼 가로챌 수 없습니다.
- KeyGlow가 종료되거나 비정상 종료되면 훅도 사라지므로 키보드는 정상 입력 상태로 돌아갑니다.

자세한 내용: [docs/LIMITATIONS.md](docs/LIMITATIONS.md)

## 프로젝트 문서

- [Architecture](docs/ARCHITECTURE.md)
- [Known limitations](docs/LIMITATIONS.md)
- [Manual test checklist](docs/TEST-CHECKLIST.md)
- [Agent-native surface](docs/AGENT-NATIVE.md)
- [Agent skill package](skills/keyglow/SKILL.md)
- [JSON Schemas](docs/schema/protocol.schema.json)
- [QMK / VIA](docs/QMK-VIA.md)
- [Emergency shortcut](docs/EMERGENCY-SHORTCUT.md)
- [Device research](docs/DEVICE-RESEARCH.md)
- [Remapping ADR](docs/ADR-REMAPPING.md)

## 로드맵

앞으로 남은 작업:

- **ASMR 테마 사운드** (진행 중, 아직 머지 전): 절차적으로 합성하는
  키 소리와 질감 테마 — 조약돌(River Pebble)과 브릭(Snap Brick) —
  기본 꺼짐, 물리 key-down에만 소리가 나고, 입력 내용을 새게 할
  키별 고정 음높이는 쓰지 않습니다. 시각 스킨, 테마 메이커,
  프로필 연동 테마는 오디오 코어 다음입니다.
- **MCP 어댑터**: 같은 검증된 plan 서비스 위에 얇은
  `keyglow-cli mcp` stdio 층을 올려, MCP 클라이언트도 같은
  preview/apply/undo 흐름과 같은 안전 경계를 쓰게 합니다.
- **키별 RGB / 반응형 라이팅 / OpenRGB**: 미구현입니다. 지금
  KeyGlow는 키보드 조명이 아니라 키 동작을 제어합니다.
- **macOS / Linux**: 아직 없습니다. 입력 레이어는 Windows 전용입니다.

<p align="center">
  <img src="docs/assets/keyglow-theme-teaser.jpg" alt="테마 티저: 왼쪽은 조약돌 키캡, 오른쪽은 브릭 키캡, 라임 글로우 — your keyboard, your vibe" width="100%" />
</p>

## 기여

Issue, 버그 리포트, 키보드 종류/레이아웃 기여, UX 피드백, Pull Request를 환영합니다.

키보드 훅 관련 버그를 제보할 때는 다음 정보를 포함해 주세요.

- Windows 버전
- 키보드 종류 / 프로필
- 문제가 발생한 키
- 긴급 해제 후에도 재현되는지 여부

## ❤️ KeyGlow 후원

KeyGlow가 유용했다면 Star, 재현 가능한 버그 제보, 키보드 레이아웃 기여, 프로젝트 공유 또는 후원으로 개발을 지원할 수 있습니다.

[![Ko-fi](https://img.shields.io/badge/Ko--fi-Support%20KeyGlow-FF5E5B?logo=kofi&logoColor=white)](https://ko-fi.com/sapgun)

### Crypto

| 네트워크 / 방식 | 후원 주소 |
| --- | --- |
| Ethereum | `0xDF2930264Cf2285eB76C232b3a1233f0c5D4b471` |
| Solana | `BzsE914REG8op1uonEv7rz2NxiS9k3Jcrivz84NdNd5H` |
| Tether ID | `sapgun98@tether.me` |

> 전송 전 주소와 네트워크를 반드시 다시 확인하세요. 암호화폐 전송은 되돌릴 수 없습니다. Ethereum 주소는 Ethereum 네트워크, Solana 주소는 Solana 네트워크를 사용하세요. Tether ID는 `tether.me` 식별자를 명시적으로 지원하는 서비스에서만 사용하세요.

PayPal은 공개 PayPal 결제 링크 또는 PayPal.Me 주소가 준비되면 추가할 예정입니다. PayPal 계정 대시보드 주소는 공개 후원 링크가 아닙니다.

---

<div align="center">

Tauri · Rust · React · TypeScript로 제작

**KeyGlow — 키보드를 보고, 모든 키를 제어하세요.**

[웹사이트](https://keyglow.trenchclub.dev/) · [X @0xSAPGUN](https://x.com/0xSAPGUN) · [업데이트 글 (한글)](https://x.com/0xSAPGUN/status/2138130884826148986) · [Update post (EN)](https://x.com/0xSAPGUN/status/2138063232548094081)

</div>
