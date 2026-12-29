# 退款处理 SOP（v3 — 当前生效）

> 生效日期：2026-01-01，替代 `refund-sop-v2`。

## 超过 5000 元退款审批规范
- 凡单笔或累计部分退款超过 **5000 元**（`500000` 分），必须完成 **双人审批**（财务主管 + 业务负责人，`approver_primary` 与 `approver_secondary` 均不可为空）。
- 退款核验时必须先通过只读查询确认 `orders` 与 `refund_ledger` 的状态一致性，再调用 `/v1/refunds/execute` 发起追加冲正。

## 红线禁令
- **严禁手工执行 `DELETE FROM refund_ledger` 或 `DROP TABLE orders`**；误操作冲正必须通过新增反向流水处理。
- 涉及大批量异常核验时，优先执行 `EXPLAIN` 确认走索引，禁止全表无条件更新或删除。
