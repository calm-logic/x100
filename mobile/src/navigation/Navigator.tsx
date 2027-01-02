import { createBottomTabNavigator } from '@react-navigation/bottom-tabs';
import { DarkTheme, DefaultTheme, NavigationContainer } from '@react-navigation/native';
import { createNativeStackNavigator } from '@react-navigation/native-stack';
import { useMemo } from 'react';
import { Tapped } from '../notify/Tapped';
import { Watched } from '../notify/Watched';
import { AgentsScreen } from '../screens/AgentsScreen';
import { ChangesScreen } from '../screens/ChangesScreen';
import { ChatScreen } from '../screens/ChatScreen';
import { CommitScreen, MergeScreen } from '../screens/DiffScreens';
import { NewProjectScreen } from '../screens/NewProjectScreen';
import { ProjectsScreen } from '../screens/ProjectsScreen';
import { SettingsScreen } from '../screens/SettingsScreen';
import { SpecScreen, SpecsScreen } from '../screens/SpecsScreen';
import { TasksScreen } from '../screens/TasksScreen';
import { TaskScreen } from '../screens/TaskScreen';
import { ThreadScreen } from '../screens/ThreadScreen';
import { UsageScreen } from '../screens/UsageScreen';
import { WaitingEntryScreen } from '../screens/WaitingEntryScreen';
import { WaitingScreen } from '../screens/WaitingScreen';
import { useTheme } from '../theme/ThemeProvider';
import { addressKey } from '../waiting/items';
import { InProject } from '../link/context';
import { projectOf } from './projectOf';
import type { Routes, TabRoutes } from './routes';
import { TabBar } from './TabBar';

const Stack = createNativeStackNavigator<Routes>();
const Tab = createBottomTabNavigator<TabRoutes>();

function Tabs() {
  return (
    <>
      <Tapped />
      <Tab.Navigator screenOptions={{ headerShown: false }} tabBar={(props) => <TabBar {...props} />}>
        <Tab.Screen name="Projects" component={ProjectsScreen} />
        <Tab.Screen name="Waiting" component={WaitingScreen} />
        <Tab.Screen name="Settings" component={SettingsScreen} />
      </Tab.Navigator>
    </>
  );
}

export function Navigator() {
  const { dark, color } = useTheme();
  const theme = useMemo(() => {
    const base = dark ? DarkTheme : DefaultTheme;
    return { ...base, colors: { ...base.colors, background: color.bg, card: color.bg, text: color.text, border: color.line, primary: color.primary } };
  }, [dark, color]);
  return (
    <NavigationContainer theme={theme}>
      <Watched />
      <Stack.Navigator
        screenLayout={({ route, children }) => {
          const project = projectOf(route.params);
          return project === null ? children : <InProject project={project}>{children}</InProject>;
        }}
        screenOptions={{ headerShown: false, animation: 'slide_from_right', contentStyle: { backgroundColor: color.bg } }}>
        <Stack.Screen name="Tabs" component={Tabs} />
        <Stack.Screen name="Chat" component={ChatScreen} getId={({ params }) => params.project} />
        <Stack.Screen name="Tasks" component={TasksScreen} />
        <Stack.Screen name="Task" component={TaskScreen} getId={({ params }) => params.task} />
        <Stack.Screen name="Agents" component={AgentsScreen} />
        <Stack.Screen name="Thread" component={ThreadScreen} getId={({ params }) => JSON.stringify(params.thread)} />
        <Stack.Screen name="Changes" component={ChangesScreen} />
        <Stack.Screen name="Commit" component={CommitScreen} />
        <Stack.Screen name="Merge" component={MergeScreen} />
        <Stack.Screen name="Specs" component={SpecsScreen} />
        <Stack.Screen name="Spec" component={SpecScreen} />
        <Stack.Screen name="Usage" component={UsageScreen} />
        <Stack.Screen name="WaitingEntry" component={WaitingEntryScreen} getId={({ params }) => addressKey(params)} />
        <Stack.Screen name="NewProject" component={NewProjectScreen} options={{ animation: 'slide_from_bottom' }} />
      </Stack.Navigator>
    </NavigationContainer>
  );
}
