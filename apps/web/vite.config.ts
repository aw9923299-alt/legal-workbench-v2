import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

export default defineConfig({
  plugins: [react()],
  build: { rollupOptions: { output: {
    manualChunks(id) {
      if (/node_modules\/(react|react-dom|scheduler)\//.test(id)) return 'react';
      if (/node_modules\/(stylis|@emotion|@ant-design\/(cssinjs|fast-color|icons-svg)|csstype|classnames|@babel)\//.test(id)) return 'styles';
      if (/node_modules\/(antd|@ant-design)\//.test(id)) return 'ant';
    },
  } } },
});
