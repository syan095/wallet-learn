# web-ui Specification

## Purpose

让练习用的外部账户在本机状态页上查看账本和链上余额、注册充值地址、按用户单位发起充值，并看到钱包推来的发送与入账消息。

## Requirements

### Requirement: External account dropdown

页面 SHALL 在 User Balances 与 Anvil Chain 之上提供外部账户下拉框。选项 SHALL 按配置中五个外部账户的顺序标为外部用户 1 到 5。打开页面时 SHALL 选中第一个。

#### Scenario: Page opens on the first external account

- **WHEN** 客户端打开状态页
- **THEN** 下拉框含五个选项，选中外部用户 1

### Requirement: Selected account shows four balances

选中账户后，页面 SHALL 显示账本 ETH、账本 TEST、pending ETH、pending TEST、Anvil ETH、Anvil TEST，无论是否已注册。账本余额 SHALL 是数据库中的 `amount`，pending 金额 SHALL 是 `pending_amount`。没有用户行或没有对应金额时，账本余额和 pending 金额 SHALL 为 0。Anvil 余额 SHALL 是该外部账户在配置 RPC 上的链上余额。已注册时 SHALL 显示充值地址和 Deposit。未注册时 SHALL 显示 Register，并且不显示充值地址。没有外部地址的用户行 SHALL NOT 使任何一个选项显示为已注册。pending 金额 SHALL 使用与同一资产账本余额相同的小数位。

#### Scenario: An unregistered account shows zero ledger balances

- **WHEN** 选中账户没有用户行，链上 ETH 与测试代币都大于 0
- **THEN** 账本和 pending 的 ETH 与 TEST 都显示为 0，两份 Anvil 余额按链上的数显示，并出现 Register

#### Scenario: A registered account shows its deposit address

- **WHEN** 用户表中有一行的外部地址等于选中账户
- **THEN** 页面显示该行的充值地址和 Deposit

#### Scenario: Pending ether is shown apart from the ledger balance

- **WHEN** 选中账户已注册，其 ETH 的 `amount` 为 0，`pending_amount` 为 1 后面 18 个 0
- **THEN** 账本 ETH 显示为 0，pending ETH 显示为 1

### Requirement: Register assigns the next deposit address

Register SHALL 由钱包进程执行。它 SHALL 分配下一个 `derivation_index`，派生对应充值地址，并把选中的外部地址写入该用户行。该外部地址已有记录时 SHALL 拒绝再次注册。状态页进程 SHALL NOT 写入数据库。

#### Scenario: The first registration takes index zero

- **WHEN** 用户表为空，客户端为外部用户 2 调用 Register
- **THEN** 新用户的 `derivation_index` 为 0，外部地址为外部用户 2

#### Scenario: Registering the same account twice

- **WHEN** 选中账户已经有用户行，客户端再次调用 Register
- **THEN** 用户行的数量和该充值地址都不变

### Requirement: The page converts amounts

页面 SHALL 按代币小数位把最小单位换成用户单位后再显示，也 SHALL 在读取金额框后按同一小数位乘回去，再把不带小数点的整数字符串交给钱包。ETH 的小数位 SHALL 为 18。TEST SHALL 使用该合约的 `decimals`。小数位数超过该小数位的输入 SHALL NOT 发送。读不到测试代币小数位时，该代币的非零金额 SHALL NOT 按 18 位显示。

#### Scenario: One ether becomes the smallest unit

- **WHEN** 金额框提交 ETH `1`
- **THEN** 发给钱包的金额字符串是 `1` 后面 18 个 0

#### Scenario: A six-decimal token uses its own scale

- **WHEN** 测试代币 `decimals` 为 6，金额框提交 TEST `1`
- **THEN** 发给钱包的金额字符串是 `1000000`

### Requirement: Deposit stays below the anvil balance

页面 SHALL 只在换算后的金额小于该资产的 Anvil 余额时提交。钱包 SHALL 用同一比较拒绝不小于 Anvil 余额的原始金额，并且 SHALL NOT 因 gas 拒绝。校验通过后，钱包 SHALL 用选中外部账户签名并广播。ETH SHALL 转到该账户的充值地址。TEST SHALL 调用配置中的测试代币，收款地址为该充值地址。这次广播 SHALL NOT 由状态页进程写入用户余额。

#### Scenario: Amount equal to the anvil balance

- **WHEN** 该资产的 Anvil 余额换算后为 `10`，金额框提交 `10`
- **THEN** 交易不发送

#### Scenario: Amount below the anvil balance

- **WHEN** 该资产的 Anvil 余额大于提交金额，且账户已注册
- **THEN** 钱包广播一笔由该外部账户签名的交易

### Requirement: Deposit messages are pushed and rendered by the page

钱包进程 SHALL 把事件写入日志。状态页 SHALL 把新事件推给已打开的页面。页面 SHALL 把事件排成正文，最新的在最上，不在正文前显示序号。日志区域高度 SHALL 固定，超出部分在该区域内滚动。超过 1000 条时 SHALL 丢掉最旧的。正文中的金额 SHALL 由页面按代币小数位显示。`credited` 的金额 SHALL 是本次入账的数量。每条 SHALL 以 `0x`、外部账户地址前 5 个十六进制字符和 `...` 开头。

#### Scenario: A credited event shows the posted amount

- **WHEN** 钱包首次入账一笔 ETH，入账的最小单位是 10^18，发送方地址前 5 个十六进制字符为 `21A67`
- **THEN** 页面能显示 `deposit seen by Wallet. Processing: depositId:`、`deposit succeeded: depositId:` 与 `token: ETH, amount: 1`，以及以 `0x21A67...` 开头的 `account credited: token: ETH, amount: 1`，且该行正文前没有序号

#### Scenario: The same deposit is not announced twice

- **WHEN** 同一个 `depositId` 已经入过账
- **THEN** 日志不再增加 seen、succeeded 或 credited

#### Scenario: The log keeps one thousand lines inside a fixed height

- **WHEN** 日志已有 1000 条，又写入一条新消息
- **THEN** 页面仍显示 1000 条，最新的一条在最上，最旧的一条被丢掉，列表在固定高度内滚动

### Requirement: Major failures render in red

页面 SHALL 用红色字显示重大错误。入账变成 `block_mismatch`、pending 金额变成负数，以及导致进程退出的错误，SHALL 各有一条这样的消息。`block_mismatch` 的消息出现时进程 SHALL 仍在运行。

#### Scenario: A block mismatch is red and the page stays up

- **WHEN** 一笔入账变为 `block_mismatch`
- **THEN** 用户信息日志里有一条红色的错误，页面仍可继续读取后续消息

#### Scenario: A fatal unwind is shown in red

- **WHEN** 退回会使 `pending_amount` 小于 0，进程即将退出
- **THEN** 用户信息日志里有一条红色的错误
