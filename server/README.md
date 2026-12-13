# FreeDesk Control Plane (Cloudflare Workers + D1)

负责账号认证、设备注册与最后在线时间记录、账号专属 EasyTier 虚拟网络凭据下发，以及可热更新的公共节点列表。

## 本地开发与验证

```powershell
cd server
npm install
npm run typecheck
npm run db:migrate:local
npm run dev
# 在另一个终端运行集成测试：
npm test
```

## 部署到你自己的 Cloudflare 账号

1. 登录 Wrangler：
   ```powershell
   npx wrangler login
   ```
2. 创建 D1 数据库并把输出的 `database_id` 填入 `wrangler.toml`：
   ```powershell
   npx wrangler d1 create freedesk-db
   ```
3. 设置生产环境 JWT 密钥（请使用高强度随机字符串）：
   ```powershell
   npx wrangler secret put JWT_SECRET
   ```
4. 执行线上数据库建表迁移并发布 Worker：
   ```powershell
   npm run db:migrate:remote
   npm run deploy
   ```
