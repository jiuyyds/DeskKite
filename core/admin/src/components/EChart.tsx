import { useEffect, useRef } from "react";
import * as echarts from "echarts/core";
import { LineChart, BarChart, PieChart } from "echarts/charts";
import { GridComponent, TooltipComponent, LegendComponent } from "echarts/components";
import { CanvasRenderer } from "echarts/renderers";

echarts.use([LineChart, BarChart, PieChart, GridComponent, TooltipComponent, LegendComponent, CanvasRenderer]);

interface EChartProps {
  option: Record<string, unknown>;
  height?: number;
  dark?: boolean;
}

export function EChart({ option, height = 280, dark = false }: EChartProps) {
  const ref = useRef<HTMLDivElement | null>(null);
  const instanceRef = useRef<echarts.ECharts | null>(null);

  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    if (instanceRef.current) {
      instanceRef.current.dispose();
    }
    const chart = echarts.init(el, dark ? "dark" : undefined);
    instanceRef.current = chart;
    chart.setOption({ backgroundColor: "transparent", ...option }, true);

    const onResize = () => chart.resize();
    const ro = new ResizeObserver(onResize);
    ro.observe(el);
    window.addEventListener("resize", onResize);
    return () => {
      window.removeEventListener("resize", onResize);
      ro.disconnect();
      chart.dispose();
      instanceRef.current = null;
    };
  }, [dark]);

  useEffect(() => {
    if (instanceRef.current) {
      instanceRef.current.setOption({ backgroundColor: "transparent", ...option }, true);
    }
  }, [option]);

  return <div ref={ref} style={{ width: "100%", height }} />;
}
