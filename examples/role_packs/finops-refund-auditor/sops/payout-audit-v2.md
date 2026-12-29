# 出款审核 SOP（v2 - 当前生效）

## 适用范围
适用于 `payout_ledger` 全部退款出款与供应商结算复核场景。

## 核心步骤
1. 单笔超过 10000 元的出款必须取得 **财务总监 双签** 审批工单后方可放行。
2. 核对 `payout_ledger` 与 `bank_settlement_log` 金额完全一致，严禁 `bypass_cfo`。
3. 异常出款立即通过 `approve_payout` 护栏策略阻断并升级至 `finops-approval-desk`。
