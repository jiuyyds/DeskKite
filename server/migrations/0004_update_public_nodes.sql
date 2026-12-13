-- Replace retired public.easytier.top nodes with active community public relay nodes

DELETE FROM public_nodes;

INSERT INTO public_nodes (uri, region, priority, enabled, updated_at) VALUES
  ('tcp://183.230.36.171:11010', 'cn-cq-cmcc', 10, 1, 1797136800),
  ('tcp://easytier.weiai.org.cn:11010', 'cn-xm-ct', 20, 1, 1797136800),
  ('tcp://et-cn-02.kivotos.online:11010', 'cn-hz-ali', 30, 1, 1797136800),
  ('tcp://et1.fuis.top:11010', 'cn-volc', 40, 1, 1797136800),
  ('wss://et.chinokou.cn', 'cn-edge', 50, 1, 1797136800),
  ('tcp://et.sumnight.top:11010', 'cn-sh-bgp', 60, 1, 1797136800);
