import { createRoot } from 'react-dom/client';
import { ConfigProvider } from 'antd';
import zhCN from 'antd/locale/zh_CN';
import { Status } from './Status';
import './style.css';

createRoot(document.getElementById('root')!).render(
  <ConfigProvider locale={zhCN} theme={{ token: {
    colorPrimary: '#315f8f', colorInfo: '#315f8f', colorSuccess: '#31735d',
    colorWarning: '#9c672c', colorError: '#a84949', colorText: '#17243a',
    colorTextSecondary: '#657083', colorBorder: '#d8dee8', borderRadius: 6,
    fontFamily: 'Inter, PingFang SC, Microsoft YaHei, system-ui, sans-serif',
  } }}>
    <Status />
  </ConfigProvider>,
);
